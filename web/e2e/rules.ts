import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import AxeBuilder from '@axe-core/playwright';
import { expect, type Locator, type Page, test } from '@playwright/test';

export interface ScreenRules {
  minTextSize: number;
  strict: boolean;
}

export interface SmallText {
  text: string;
  size: number;
}

export interface AxeFinding {
  id: string;
  impact: string;
  help: string;
  targets: string[];
}

export interface ScreenReport {
  screen: string;
  width: number;
  minTextSize: number;
  smallText: SmallText[];
  horizontalOverflow: number;
  axe: AxeFinding[];
}

export const SCREEN_RULES: ScreenRules = {
  minTextSize: 14,
  strict: process.env.ASTRUM_E2E_STRICT_SCREENS === '1',
};

const SIZES = [
  { width: 1440, height: 900 },
  { width: 390, height: 844 },
] as const;
const CHECK_TIME = 10_000;
const SETTLE_TIME = 300;

function findSmallText(minimum: number): SmallText[] {
  const found: SmallText[] = [];
  const shown = (element: Element) => {
    if (!element.checkVisibility({ visibilityProperty: true, opacityProperty: true })) {
      return false;
    }
    for (let current: Element | null = element; current; current = current.parentElement) {
      const box = current.getBoundingClientRect();
      const style = getComputedStyle(current);
      const collapsed = box.width <= 1 || box.height <= 1;
      if (collapsed && style.display !== 'contents' && style.overflow !== 'visible') {
        return false;
      }
    }
    return true;
  };
  const note = (element: Element, text: string) => {
    const size = Number.parseFloat(getComputedStyle(element).fontSize);
    if (size < minimum && shown(element)) {
      found.push({ text: text.slice(0, 80), size });
    }
  };
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const element = node.parentElement;
    const text = node.textContent?.trim();
    if (!element || !text) {
      continue;
    }
    const range = document.createRange();
    range.selectNodeContents(node);
    const box = range.getBoundingClientRect();
    if (box.width > 0 && box.height > 0 && box.right > 0) {
      note(element, text);
    }
  }
  for (const field of document.querySelectorAll<HTMLInputElement | HTMLTextAreaElement>('input, textarea')) {
    const text = field.type === 'password' ? '' : field.value || field.placeholder;
    if (field.type !== 'checkbox' && field.type !== 'radio' && field.type !== 'hidden' && text) {
      note(field, text);
    }
  }
  return found;
}

export async function checkScreen(page: Page, screen: string, rules: ScreenRules): Promise<ScreenReport> {
  const info = test.info();
  info.setTimeout(info.timeout + CHECK_TIME);
  const smallText = await page.evaluate(findSmallText, rules.minTextSize);
  const horizontalOverflow = await page.evaluate(() =>
    Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
  );
  const { violations } = await new AxeBuilder({ page }).analyze();
  const report: ScreenReport = {
    screen,
    width: page.viewportSize()?.width ?? 0,
    minTextSize: rules.minTextSize,
    smallText,
    horizontalOverflow,
    axe: violations.map((violation) => ({
      id: violation.id,
      impact: violation.impact ?? 'unknown',
      help: violation.help,
      targets: violation.nodes.map((node) => node.target.join(' ')),
    })),
  };
  const body = JSON.stringify(report, null, 2);
  const dir = process.env.ASTRUM_SHOTS_DIR;
  if (dir) {
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, `${screen}.rules.json`), body);
  } else {
    await info.attach(`${screen}.rules.json`, { body, contentType: 'application/json' });
  }
  if (rules.strict) {
    expect.soft(report.smallText, `${screen}: text under ${rules.minTextSize}px`).toEqual([]);
    expect.soft(report.horizontalOverflow, `${screen}: horizontal scroll`).toBe(0);
    expect.soft(report.axe, `${screen}: axe violations`).toEqual([]);
  }
  return report;
}

export async function captureScreen(page: Page, name: string, rules: ScreenRules): Promise<void> {
  const before = page.viewportSize();
  const dir = process.env.ASTRUM_SHOTS_DIR;
  for (const size of SIZES) {
    await page.setViewportSize(size);
    await page.waitForTimeout(SETTLE_TIME);
    const screen = `${name}-${size.width}`;
    await checkScreen(page, screen, rules);
    if (dir) {
      await page.screenshot({ path: join(dir, `${screen}.png`) });
    }
  }
  if (before) {
    await page.setViewportSize(before);
  }
}

export async function shootWhenAsked(page: Page, name: string, ready: Locator): Promise<void> {
  if (process.env.ASTRUM_SHOTS_DIR) {
    await expect(ready).toBeVisible();
    await captureScreen(page, name, SCREEN_RULES);
  }
}
