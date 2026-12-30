import { type ComponentFixture, TestBed } from '@angular/core/testing';
import { providePhoenixIcons } from '@globalart/phoenix-ui';
import { beforeEach, describe, expect, it } from 'vitest';
import { ProbePage } from './probe-page';

async function press(fixture: ComponentFixture<ProbePage>, label: string): Promise<void> {
  const host: HTMLElement = fixture.nativeElement;
  const button = [...host.querySelectorAll('button')].find((found) => found.textContent?.trim() === label);
  expect(button, label).toBeDefined();
  button?.click();
  await fixture.whenStable();
}

describe('ProbePage without zone.js', () => {
  beforeEach(() => TestBed.configureTestingModule({ providers: [providePhoenixIcons()] }));

  it('shows the sort chosen on a column header', async () => {
    const fixture = TestBed.createComponent(ProbePage);
    await fixture.whenStable();

    await press(fixture, 'Downloads');

    expect(fixture.nativeElement.textContent).toContain('Sort: downloads asc');
  });
});
