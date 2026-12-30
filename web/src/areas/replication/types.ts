import type { RepositoryType } from '../../api/types';

export const ITEM_STATES = ['dead', 'pending', 'leased'] as const;

export interface ReplicationRemote {
  id: string;
  name: string;
  url: string;
  hasToken: boolean;
  useTrustStore: boolean;
  allowPrivateNetwork: boolean;
  maxConcurrency: number;
  maxBytesPerSecond: number | null;
  remoteInstanceId: string | null;
  remoteVersion: string | null;
  checkedAt: string | null;
  failures: number;
  suspendedUntil: string | null;
  lastError: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface Replication {
  id: string;
  name: string;
  sourceRepository: string;
  remoteId: string;
  remoteRepository: string;
  enabled: boolean;
  nameFilter: string | null;
  versionFilter: string | null;
  propagateDeletes: boolean;
  settleSeconds: number;
  reconcileMinutes: number;
  alertChannels: string[];
  alertState: string;
  lastSuccessAt: string | null;
  lastFailureAt: string | null;
  lastError: string | null;
  lastReconcileAt: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface ReplicationStatusRemote {
  suspendedUntil: string | null;
  failures: number;
  lastError: string | null;
}

export interface ReplicationStatus {
  enabled: boolean;
  pending: number;
  leased: number;
  dead: number;
  lagSeconds: number | null;
  lastSuccessAt: string | null;
  lastFailureAt: string | null;
  lastError: string | null;
  lastReconcileAt: string | null;
  alertState: string;
  remote: ReplicationStatusRemote;
}

export type ItemState = (typeof ITEM_STATES)[number];

export interface ReplicationItem {
  id: number;
  key: string;
  state: ItemState;
  reason: string;
  attempts: number;
  notBefore: string;
  firstQueuedAt: string;
  lastError: string | null;
}

export interface ItemPage {
  items: ReplicationItem[];
  next: number | null;
}

export interface ItemIds {
  ids: number[];
}

export interface ItemsAll {
  all: true;
}

export type ItemSelection = ItemIds | ItemsAll;

export interface RetryAnswer {
  retried: number;
}

export interface DiscardAnswer {
  discarded: number;
}

export interface RemoteBody {
  name: string;
  url: string;
  token?: string;
  useTrustStore: boolean;
  allowPrivateNetwork: boolean;
  maxConcurrency: number;
  maxBytesPerSecond: number | null;
}

export interface ReplicationBody {
  name: string;
  sourceRepository: string;
  remoteId: string;
  remoteRepository: string;
  enabled: boolean;
  nameFilter: string | null;
  versionFilter: string | null;
  propagateDeletes: boolean;
  settleSeconds: number;
  reconcileMinutes: number;
  alertChannels: string[];
}

export interface RemoteCheckOk {
  ok: true;
  protocol: number;
  instanceId: string;
  version: string;
  formats: string[];
}

export interface RemoteCheckError {
  kind: string;
  message: string;
}

export interface RemoteCheckFailure {
  ok: false;
  error: RemoteCheckError;
}

export type RemoteCheck = RemoteCheckOk | RemoteCheckFailure;

export interface ComponentItem {
  repository: string;
  format: string;
  group: string | null;
  name: string;
  version: string;
}

export interface ComponentPage {
  items: ComponentItem[];
  continuationToken: string | null;
}

export interface SourceRepository {
  name: string;
  format: string;
  type: RepositoryType;
}
