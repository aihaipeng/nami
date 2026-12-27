import { lazy, type ComponentType } from 'react';
import type { ViewProps } from '../App';
import type { ClipboardDetailProps } from '../clipboard/ClipboardDetail';

function createLazyComponent<P extends object>(loader: () => Promise<{ default: ComponentType<P> }>) {
  let promise: Promise<{ default: ComponentType<P> }> | null = null;
  let Resolved: ComponentType<P> | null = null;
  const load = () => (promise ??= loader()
    .then((module) => {
      Resolved = module.default;
      return module;
    })
    .catch((err) => {
      promise = null;
      throw err;
    }));
  const isLoaded = () => Resolved !== null;
  const Lazy = lazy(load);
  function View(props: P) {
    return Resolved ? <Resolved {...props} /> : <Lazy {...props} />;
  }
  return [View, load, isLoaded] as const;
}

export function lazyView(loader: () => Promise<{ default: ComponentType<ViewProps> }>) {
  return createLazyComponent<ViewProps>(loader);
}

export const [RecordsWorkspace, loadRecordsWorkspace] = lazyView(() => import('./RecordsWorkspace').then((module) => ({ default: module.RecordsWorkspace })));
export const [ClipboardDetailHost, loadClipboardDetailHost] = lazyView(() => import('../clipboard/ClipboardDetailHost').then((module) => ({ default: module.ClipboardDetailHost })));
export const [ClipboardDetailView, loadClipboardDetail, isClipboardDetailLoaded] = createLazyComponent<ClipboardDetailProps>(() => import('../clipboard/ClipboardDetail').then((module) => ({ default: module.ClipboardDetail })));
export const [ClipboardHost, loadClipboardHost] = lazyView(() => import('../clipboard/ClipboardHost').then((module) => ({ default: module.ClipboardHost })));
