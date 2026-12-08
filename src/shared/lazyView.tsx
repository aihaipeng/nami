import { lazy, type ComponentType } from 'react';
import type { ViewProps } from '../App';

export function lazyView(loader: () => Promise<{ default: ComponentType<ViewProps> }>) {
  let promise: Promise<{ default: ComponentType<ViewProps> }> | null = null;
  let Resolved: ComponentType<ViewProps> | null = null;
  const load = () => (promise ??= loader()
    .then((module) => {
      Resolved = module.default;
      return module;
    })
    .catch((err) => {
      promise = null;
      throw err;
    }));
  const Lazy = lazy(load);
  function View(props: ViewProps) {
    return Resolved ? <Resolved {...props} /> : <Lazy {...props} />;
  }
  return [View, load] as const;
}

export const [RecordsWorkspace, loadRecordsWorkspace] = lazyView(() => import('./RecordsWorkspace').then((module) => ({ default: module.RecordsWorkspace })));
export const [ClipboardDetailHost, loadClipboardDetailHost] = lazyView(() => import('../clipboard/ClipboardDetailHost').then((module) => ({ default: module.ClipboardDetailHost })));
export const [ClipboardHost, loadClipboardHost] = lazyView(() => import('../clipboard/ClipboardHost').then((module) => ({ default: module.ClipboardHost })));
