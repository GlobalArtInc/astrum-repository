import type { Routes } from '@angular/router';

export const routes: Routes = [
  { path: '__probe', loadComponent: () => import('../probe/probe-page').then((module) => module.ProbePage) },
  { path: '**', children: [] },
];
