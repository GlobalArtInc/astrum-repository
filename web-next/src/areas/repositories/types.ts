import type { RepositoryDomain, RepositoryType } from '../../api/types';

export interface RepositoryFlags {
  browse: boolean;
  read: boolean;
  add: boolean;
  edit: boolean;
  delete: boolean;
  admin: boolean;
  adminEdit: boolean;
  adminDelete: boolean;
}

export interface UiRepository {
  name: string;
  format: string;
  type: RepositoryType;
  url: string;
  online: boolean;
  blobStoreName: string | null;
  remoteUrl: string | null;
  members?: string[];
  memberOf: string[];
  componentCount: number | null;
  assetCount: number | null;
  totalSize: number | null;
  lastUploaded: string | null;
  limited: boolean;
  permissions: RepositoryFlags;
  anonymousAccess: boolean;
  domain?: RepositoryDomain;
}

export interface RepositoryQuota {
  limitBytes: number | null;
  warnPercent: number;
  enforce: boolean;
}

export interface RepositoryUsage {
  assets: number;
  bytes: number;
  quota: RepositoryQuota | null;
  percentUsed: number | null;
}

export interface Recipe {
  id: string;
  format: string;
  apiFormat: string;
  type: RepositoryType;
}

export interface BlobStoreSummary {
  name: string;
  type: string;
  unavailable: boolean;
}

export interface AuditEvent {
  id: number;
  at: string;
  domain: string;
  type: string;
  context: string;
  initiator: string;
  attributes: Record<string, unknown> | null;
}

export const USAGE_PERIODS = [30, 90, 365] as const;

export type UsagePeriod = (typeof USAGE_PERIODS)[number];

export interface UsageHistoryPoint {
  day: string;
  components: number;
  assets: number;
  bytes: number;
  downloads: number;
}

export type UsageSeries = Record<string, number[]>;
