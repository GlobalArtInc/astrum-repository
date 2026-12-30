import type { Vars } from './translate';

export { readCookie } from './language';
export type Translate = (key: string, vars?: Vars) => string;
