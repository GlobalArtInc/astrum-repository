import {
  ChangeDetectionStrategy,
  Component,
  computed,
  inject,
  signal,
  type TemplateRef,
} from '@angular/core';
import {
  PhxButtonComponent,
  type PhxColumn,
  PhxConfirmService,
  PhxListTableComponent,
  PhxModalService,
  PhxSelectComponent,
  type PhxSelectOption,
  type PhxSort,
  type PhxToastRef,
  PhxToastService,
} from '@globalart/phoenix-ui';
import type { ProbeRow } from './probe-page.types';

const SHORT_TOAST_MS = 1500;

@Component({
  selector: 'ast-probe-page',
  imports: [PhxButtonComponent, PhxListTableComponent, PhxSelectComponent],
  templateUrl: './probe-page.html',
  styleUrl: './probe-page.css',
  changeDetection: ChangeDetectionStrategy.OnPush,
})
export class ProbePage {
  private readonly modals = inject(PhxModalService);
  private readonly confirms = inject(PhxConfirmService);
  private readonly toasts = inject(PhxToastService);

  protected readonly fruits: PhxSelectOption<string>[] = [
    { value: 'apple', label: 'Apple' },
    { value: 'pear', label: 'Pear' },
  ];
  protected readonly fruit = signal<string | string[] | null>(null);

  protected readonly count = signal(0);
  protected readonly modalResult = signal('none');

  protected readonly confirmResult = signal('none');

  protected readonly toast = signal<PhxToastRef | null>(null);
  protected readonly toastResult = signal('none');

  protected readonly columns: PhxColumn<ProbeRow>[] = [
    { key: 'name', label: 'Package', primary: true, sortable: true },
    { key: 'downloads', label: 'Downloads', type: 'number', sortable: true },
  ];
  protected readonly rows = signal<ProbeRow[]>([
    { id: 'bravo', name: 'bravo', downloads: 5 },
    { id: 'alpha', name: 'alpha', downloads: 30 },
    { id: 'charlie', name: 'charlie', downloads: 1 },
  ]);
  protected readonly sort = signal<PhxSort[]>([]);
  protected readonly sortText = computed(
    () =>
      this.sort()
        .map((entry) => `${entry.key} ${entry.dir}`)
        .join(', ') || 'none',
  );

  protected openModal(content: TemplateRef<unknown>): void {
    this.modals
      .open<unknown, unknown, string>(content, { title: 'Counter', width: 400 })
      .afterClosed.subscribe((result) => this.modalResult.set(result ?? 'dismissed'));
  }

  protected increment(): void {
    this.count.update((count) => count + 1);
  }

  protected async askToConfirm(): Promise<void> {
    const confirmed = await this.confirms.confirm({
      title: 'Delete the probe?',
      text: 'Nothing is really deleted.',
      confirmLabel: 'Delete',
      destructive: true,
    });
    this.confirmResult.set(confirmed ? 'confirmed' : 'cancelled');
  }

  protected showToast(): void {
    this.track(this.toasts.show({ text: 'Saved', timeout: 0 }));
  }

  protected showShortToast(): void {
    this.track(this.toasts.show({ text: 'Gone soon', timeout: SHORT_TOAST_MS }));
  }

  protected updateToast(): void {
    this.toast()?.update({ text: 'Saved again' });
  }

  protected addRow(): void {
    this.rows.update((rows) => [...rows, { id: `delta-${rows.length}`, name: 'delta', downloads: 12 }]);
  }

  private track(ref: PhxToastRef): void {
    this.toast.set(ref);
    this.toastResult.set('shown');
    ref.afterClosed.subscribe((reason) => {
      this.toast.set(null);
      this.toastResult.set(`closed by ${reason}`);
    });
  }
}
