export type StoreType = 'file' | 's3' | 'remote' | 'group';

export interface SoftQuota {
  type: string;
  limit: number;
}

export type ForecastBasis = 'capacity' | 'softQuota';

export interface StoreForecast {
  daysUntilFull: number | null;
  bytesPerDay: number | null;
  basis: ForecastBasis | null;
  sampleDays: number;
}

export interface UiBlobStore {
  name: string;
  type: string;
  path?: string;
  bucket?: string;
  region?: string;
  prefix?: string;
  url?: string;
  members?: string[];
  fillPolicy?: string;
  unavailable: boolean;
  blobCount: number;
  totalSize: number;
  availableSpace: number | null;
  softQuota: SoftQuota | null;
  quotaStatus: { violation: boolean; message: string } | null;
  forecast: StoreForecast | null;
  repositories: string[];
  repositoryCount: number;
  groups: string[];
  deletable: boolean;
}

export interface BlobStoreUsage {
  assets: number;
  bytes: number;
}
