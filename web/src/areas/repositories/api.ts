import { keepPreviousData } from '@tanstack/react-query';
import { INTERNAL, path, type RepositoryType, useApi, V1, withQuery } from '../../api';
import type { Recipe, UiRepository, UsageHistoryPoint, UsageSeries } from './types';

export const UI_REPOSITORIES = `${INTERNAL}/ui/repositories`;
export const RECIPES = `${INTERNAL}/ui/repositories/recipes`;
export const BLOB_STORES = `${V1}/blobstores`;
export const REPOSITORIES = `${V1}/repositories`;

export function useUiRepositories() {
  return useApi<UiRepository[]>(UI_REPOSITORIES);
}

export function useRecipes() {
  return useApi<Recipe[]>(RECIPES);
}

export const USAGE_HISTORY = `${INTERNAL}/ui/usage-history`;

export function usageHistoryPath(name: string, days: number): string {
  return withQuery(path`/service/rest/v1/repositories/${name}/usage/history`, { days });
}

export function useUsageSeries(days: number) {
  return useApi<UsageSeries>(withQuery(USAGE_HISTORY, { days }));
}

export function useUsageHistory(name: string, days: number) {
  return useApi<UsageHistoryPoint[]>(usageHistoryPath(name, days), { placeholderData: keepPreviousData });
}

export function documentPath(apiFormat: string, type: RepositoryType, name: string): string {
  return path`/service/rest/v1/repositories/${apiFormat}/${type}/${name}`;
}

export function createPath(apiFormat: string, type: RepositoryType): string {
  return path`/service/rest/v1/repositories/${apiFormat}/${type}`;
}

export function repositoryPath(name: string): string {
  return path`/service/rest/v1/repositories/${name}`;
}

export function usagePath(name: string): string {
  return path`/service/rest/v1/repositories/${name}/usage`;
}

export function auditPath(name: string, limit: number): string {
  return withQuery(`${INTERNAL}/audit`, { repository: name, limit });
}

export function editAddress(name: string, tab?: string): string {
  const base = path`/admin/repository/repositories/${name}`;
  return tab ? `${base}?tab=${encodeURIComponent(tab)}` : base;
}

export function createAddress(format: string, type: RepositoryType): string {
  return path`/admin/repository/repositories/create/${format}/${type}`;
}

export function browseAddress(name: string): string {
  return path`/browse/${name}`;
}

export const LIST_ADDRESS = '/admin/repository/repositories';
export const CREATE_ADDRESS = '/admin/repository/repositories/create';
