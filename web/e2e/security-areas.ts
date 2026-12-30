import type { Locator, Page } from '@playwright/test';
import { expect } from './fixtures';
import { type AdminApi, signInAs } from './security-support';

const PASSWORD = 'outsider-password';

export async function signInWithout(
  page: Page,
  admin: AdminApi,
  userId: string,
  privileges: string[],
): Promise<void> {
  await admin.role(`${userId}-role`, privileges);
  await admin.user(userId, PASSWORD, [`${userId}-role`]);
  await signInAs(page, userId, PASSWORD);
}

export async function expectNoTiles(page: Page, shown: RegExp, hidden: RegExp[]): Promise<void> {
  await page.goto('/settings');
  await expect(page.getByRole('link', { name: shown })).toBeVisible();
  for (const name of hidden) {
    await expect(page.getByRole('link', { name })).toHaveCount(0);
  }
}

export async function expectClosed(page: Page, paths: string[]): Promise<void> {
  for (const path of paths) {
    await page.goto(path);
    await expect(page.getByRole('heading', { level: 1, name: 'You cannot open this page' })).toBeVisible();
  }
}

export async function pick(page: Page, combobox: Locator, option: string): Promise<void> {
  await combobox.click();
  await page.getByRole('option', { name: option, exact: true }).click();
}
