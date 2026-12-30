import { INTERNAL, path, useApi } from '../../api';
import type { BlobStoreUsage, StoreType, UiBlobStore } from './types';

export const UI_BLOB_STORES = `${INTERNAL}/ui/blobstores`;
export const LIST_ADDRESS = '/admin/repository/blobstores';
export const CREATE_ADDRESS = '/admin/repository/blobstores/create';

export const STORE_TYPES: readonly StoreType[] = ['file', 's3', 'remote', 'group'];

export function daysUntilFull(store: UiBlobStore): number | null {
  const days = store.forecast?.daysUntilFull;
  return days === null || days === undefined ? null : Math.max(1, Math.ceil(days));
}

export function storeType(value: string): StoreType | null {
  const lower = value.toLowerCase();
  return (STORE_TYPES as readonly string[]).includes(lower) ? (lower as StoreType) : null;
}

export function useUiBlobStores() {
  return useApi<UiBlobStore[]>(UI_BLOB_STORES);
}

export function usageAddress(name: string): string {
  return path`/service/rest/internal/ui/blobstores/${name}/usage`;
}

export function useBlobStoreUsage(name: string) {
  return useApi<BlobStoreUsage>(usageAddress(name));
}

export function storeAddress(type: StoreType, name: string): string {
  return path`/admin/repository/blobstores/${type}/${name}`;
}

export function createAddress(type: StoreType): string {
  return path`/admin/repository/blobstores/create/${type}`;
}

export function configPath(type: StoreType, name?: string): string {
  return name === undefined
    ? path`/service/rest/v1/blobstores/${type}`
    : path`/service/rest/v1/blobstores/${type}/${name}`;
}

export function convertPath(name: string, member: string): string {
  return path`/service/rest/v1/blobstores/group/convert/${name}/${member}`;
}

export function deletePath(name: string): string {
  return path`/service/rest/v1/blobstores/${name}`;
}
