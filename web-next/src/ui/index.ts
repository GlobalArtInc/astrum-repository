export type Tone = 'neutral' | 'info' | 'success' | 'warning' | 'danger';

export interface Option {
  value: string;
  label: string;
}

export type Errors<T> = Partial<Record<keyof T & string, string>>;
