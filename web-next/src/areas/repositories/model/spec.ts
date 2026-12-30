import type { RepositoryType, UiFormat } from '../../../api';

export interface Spec {
  format: string;
  type: RepositoryType;
}

const WRITABLE_MEMBER = new Set(['cargo', 'docker', 'jsr', 'swift']);
const API_NAMES: Record<string, string> = { maven2: 'maven' };
export const TYPES: readonly RepositoryType[] = ['hosted', 'proxy', 'group'];

export function isRepositoryType(value: unknown): value is RepositoryType {
  return typeof value === 'string' && (TYPES as readonly string[]).includes(value);
}

export function apiFormat(format: string, formats: readonly UiFormat[] = []): string {
  return formats.find((known) => known.id === format)?.apiName ?? API_NAMES[format] ?? format;
}

export function formatFromUrl(segment: string, formats: readonly UiFormat[] = []): string {
  const known = formats.find((format) => format.id === segment || format.apiName === segment);
  if (known) {
    return known.id;
  }
  const byApiName = Object.entries(API_NAMES).find(([, apiName]) => apiName === segment);
  return byApiName ? byApiName[0] : segment;
}

export const sections = {
  writePolicy: (spec: Spec) => spec.type === 'hosted',
  latestPolicy: (spec: Spec) => spec.format === 'docker' && spec.type === 'hosted',
  immutableTags: (spec: Spec) => spec.format === 'docker' && spec.type === 'hosted',
  proxy: (spec: Spec) => spec.type === 'proxy',
  group: (spec: Spec) => spec.type === 'group',
  routingRule: (spec: Spec) => spec.type === 'proxy' || spec.type === 'group',
  quota: (spec: Spec) => spec.type !== 'group',
  policy: (spec: Spec) => spec.type !== 'group',
  writableMember: (spec: Spec) => spec.type === 'group' && WRITABLE_MEMBER.has(spec.format),
  preemptive: (spec: Spec) => spec.format === 'maven2' && spec.type === 'proxy',
  maven: (spec: Spec) => spec.format === 'maven2' && spec.type !== 'group',
  docker: (spec: Spec) => spec.format === 'docker',
  dockerProxy: (spec: Spec) => spec.format === 'docker' && spec.type === 'proxy',
  raw: (spec: Spec) => spec.format === 'raw',
  rawQuery: (spec: Spec) => spec.format === 'raw' && spec.type === 'proxy',
  nugetProxy: (spec: Spec) => spec.format === 'nuget' && spec.type === 'proxy',
  terraform: (spec: Spec) => spec.format === 'terraform',
  terraformSigning: (spec: Spec) => spec.format === 'terraform' && spec.type === 'hosted',
  yum: (spec: Spec) => spec.format === 'yum' && spec.type === 'hosted',
  yumSigning: (spec: Spec) => spec.format === 'yum',
  cargo: (spec: Spec) => spec.format === 'cargo',
  apt: (spec: Spec) => spec.format === 'apt',
  alpineSigning: (spec: Spec) => spec.format === 'alpine',
  hexSigning: (spec: Spec) => spec.format === 'hex' && spec.type !== 'proxy',
  pacmanSigning: (spec: Spec) => spec.format === 'pacman',
  conanProxy: (spec: Spec) => spec.format === 'conan' && spec.type === 'proxy',
  nix: (spec: Spec) => spec.format === 'nix',
};
