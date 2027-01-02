// @vitest-environment jsdom
// @ts-expect-error Node built-in used by Vitest without @types/node in browser tsconfig.
import { readFileSync } from 'node:fs';
import { act, fireEvent, render, renderHook, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { bridge, calls, emit, flushFrames, mount, windowState } from './harness';
import { ClipboardDetail, type ClipboardDetailData } from '../../src/clipboard/ClipboardDetail';
import { ClipboardImageDataPreview, ClipboardUrlCard } from '../../src/clipboard/ClipboardSmartDetail';
import { ImagePreview } from '../../src/clipboard/ClipboardMedia';
import { useRecordPointer } from '../../src/shared/recordFocus';
import { computeVectorRasterSize, decodeUtf8Base64, prepareSmartImageForEnlarge, rasterizeVectorImageForEnlarge, sizeSvgMarkup } from '../../src/clipboard/imageDataExport';
import * as imagePaletteModule from '../../src/clipboard/imagePalette';
import { clearDetailLinkPreviewCache, getCachedDetailLinkPreview, putCachedDetailLinkPreview } from '../../src/clipboard/linkPreview';
import * as contentRecognitionModule from '../../src/clipboard/contentRecognition';
import * as smartDetailModule from '../../src/clipboard/smartDetail';
import { formatLocalTimestamp } from '../../src/clipboard/smartDetail';
import { PREVIEW_MAX_PARAGRAPH_BYTES, PREVIEW_MAX_TOTAL_BYTES } from '../../src/clipboard/previewText';
import { DEFAULT_SMART_VIEWS } from '../../src/shared/smartViews';
import { listen } from '@tauri-apps/api/event';
import { translator } from '../../src/shared/i18n';
import { useDetailLinkPreview } from '../../src/clipboard/useDetailLinkPreview';

let records: ClipboardDetailData[];
let fetchDetail: ((id: string) => Promise<ClipboardDetailData>) | undefined;
const pane = () => screen.getByRole('region', { name: 'Clipboard preview' });
const row = (id: string) => document.querySelector<HTMLElement>(`.clipboard-panel [data-record-id="${id}"]`)!;
const first = () => records.find(({ id }) => id === 'first')!;
const expectNoCopyButtons = () => expect(within(pane().querySelector<HTMLElement>('.clipboard-detail-content')!).queryAllByRole('button', { name: /^Copy\b/ })).toHaveLength(0);
beforeEach(() => {
  bridge.snapshot.bookmarkGroups = [
    { id: 'bm-1', name: 'Tag 1', color: 'amber', position: 0, createdAt: 1 },
  ];
  fetchDetail = undefined;
  records = [
    { id: 'pinned', kind: 'text', title: '', text: 'Pinned text', date: '2026-11-16T10:00:00Z', isFavorite: false, bookmarkId: null, isPinned: true, width: null, height: null, size: null, characterCount: 11, files: [] },
    { id: 'first', kind: 'text', title: '', text: 'Complete first text\n'.repeat(60), date: '2026-11-16T09:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false, sourceApp: { name: 'An application with its complete long name', iconDataUrl: 'data:image/png;base64,abc' }, width: null, height: null, size: null, characterCount: 1200, files: [] },
    { id: 'second', kind: 'text', title: '', text: 'Second text', date: '2026-11-16T08:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false, width: null, height: null, size: null, characterCount: 11, files: [] },
  ];
  bridge.snapshot.capabilities.nativeHistory = false;
  bridge.snapshot.capabilities.nativeChrome = false;
  bridge.snapshot.clipboardControls.recordsOpenFocus = 'list';
  bridge.snapshot.clipboardControls.hoverPreviewEnabled = false;
  bridge.snapshot.window.standaloneTranslationVisible = false;
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = false;
  bridge.snapshot.window.clipboardExtent = bridge.snapshot.window.clipboardWidth;
  bridge.snapshot.window.rightExtent = 0;
  const original = bridge.invoke.getMockImplementation()!;
  let revision = 0;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    const id = (args as { recordId?: string })?.recordId;
    if (name === 'clipboard_query') {
      const page = { records: records.map(({ sourceApp, text, ...record }) => ({ ...record, text: text.slice(0, 120), sourceAppId: sourceApp ? 1 : null })), sources: { 1: first().sourceApp }, totalRecords: records.length, hasMore: false, cursor: null };
      return { page, alternate: { ...page, records: [], totalRecords: 0 } };
    }
    if (name === 'clipboard_record_detail') return fetchDetail ? fetchDetail(id!) : structuredClone(records.find((record) => record.id === id)!);
    if (name === 'clipboard_record_use') return { status: 'dispatched', copyStatus: 'current', code: null };
    if (name === 'clipboard_record_copy') return { status: 'dispatched', copyStatus: 'current', code: null };
    if (name === 'bookmark_group_create') {
      const payload = args as { name: string; color: string };
      const created = {
        id: `bm-${bridge.snapshot.bookmarkGroups.length + 1}`,
        name: payload.name,
        color: payload.color as 'amber',
        position: bridge.snapshot.bookmarkGroups.length,
        createdAt: Date.now(),
      };
      bridge.snapshot.bookmarkGroups = [...bridge.snapshot.bookmarkGroups, created];
      bridge.listeners.get('bookmark_groups_changed')?.forEach((callback) => callback({ payload: bridge.snapshot.bookmarkGroups }));
      return created;
    }
    if (name === 'clipboard_record_update') {
      const record = records.find((record) => record.id === id)!;
      const action = (args as { action: string }).action;
      if (action === 'favorite') {
        record.isFavorite = !record.isFavorite;
        record.bookmarkId = record.isFavorite ? (bridge.snapshot.bookmarkGroups[0]?.id ?? null) : null;
      }
      if (action === 'bookmark') {
        const { bookmarkId, bookmarkIds } = args as { bookmarkId?: string | null; bookmarkIds?: string[] };
        const nextIds = bookmarkIds ?? (bookmarkId ? [bookmarkId] : []);
        (record as { bookmarkIds?: string[] }).bookmarkIds = [...nextIds];
        record.bookmarkId = nextIds.at(-1) ?? null;
        record.isFavorite = nextIds.length > 0;
      }
      if (action === 'pin') record.isPinned = !record.isPinned;
      if (action === 'delete') records = records.filter((record) => record.id !== id);
      if (action === 'edit') {
        const payload = args as { title?: string; text?: string };
        if (payload.title !== undefined) record.title = payload.title || undefined;
        if (payload.text !== undefined) {
          record.text = payload.text;
          record.characterCount = Array.from(payload.text).length;
        }
      }
      const changePayload = action === 'delete'
        ? { revision: ++revision, immediate: true, recordId: id, deleted: true }
        : { revision: ++revision, immediate: true };
      bridge.listeners.get('clipboard_changed')?.forEach((callback) => callback({ payload: changePayload }));
    }
    return original(name, args);
  });
});
async function open() {
  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(first().text));
}
function direct() {
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
  bridge.snapshot.window.clipboardDetailId = 'first';
  return render(<ClipboardDetail snapshot={bridge.snapshot} native t={translator('en')} command={async (name, args) => { await bridge.invoke(name, args); }} activity={vi.fn()} />);
}

describe('clipboard details', () => {
  it('keeps Image/Text switcher always visible on images, hides Translate until recognized text is shown, and never renders inline index prompts', async () => {
    records[1] = { ...first(), kind: 'image', imageIndexStatus: 'unindexed' };
    direct();
    await waitFor(() => expect(pane().querySelector('.clipboard-image-preview')).not.toBeNull());
    expect(within(pane()).queryByRole('button', { name: 'Translate' })).toBeNull();
    expect(within(pane()).queryByRole('button', { name: 'Extract text' })).toBeNull();
    expect(within(pane()).getByRole('tablist', { name: 'Image view' })).toBeTruthy();
    expect(pane().querySelector('.clipboard-image-index-action')).toBeNull();
    expect(within(pane()).queryByRole('button', { name: 'Index image text' })).toBeNull();
    expect(within(pane()).queryByText('Image text not indexed')).toBeNull();
    first().imageIndexStatus = 'failed';
    await emit('clipboard_changed', 30);
    await waitFor(() => expect(within(pane()).queryByRole('button', { name: 'Translate' })).toBeNull());
    expect(within(pane()).getByRole('tablist', { name: 'Image view' })).toBeTruthy();
    expect(pane().querySelector('.clipboard-image-index-action')).toBeNull();
    expect(within(pane()).queryByRole('button', { name: 'Retry' })).toBeNull();
    expect(within(pane()).queryByText('Could not index image text')).toBeNull();
    first().imageIndexStatus = 'empty';
    await emit('clipboard_changed', 31);
    await waitFor(() => expect(within(pane()).queryByRole('button', { name: 'Translate' })).toBeNull());
    expect(within(pane()).getByRole('tablist', { name: 'Image view' })).toBeTruthy();
    expect(pane().querySelector('.clipboard-image-index-action')).toBeNull();
    expect(within(pane()).queryByText('No text recognized')).toBeNull();
    first().imageIndexStatus = 'indexed';
    first().ocrText = 'Recognized text';
    await emit('clipboard_changed', 32);
    expect(await within(pane()).findByRole('tablist', { name: 'Image view' })).toBeTruthy();
    expect(within(pane()).queryByRole('button', { name: 'Translate' })).toBeNull();
    expect(within(pane()).queryByText('Image text is searchable')).toBeNull();
    expect(pane().querySelector('.clipboard-image-index-action')).toBeNull();
    fireEvent.click(within(pane()).getByRole('tab', { name: 'Text' }));
    expect(await within(pane()).findByRole('button', { name: 'Translate' })).toBeTruthy();
    expect(calls('clipboard_record_use')).toHaveLength(0);
  });
  it('retains an image detail during pointer movement and automatic focus until explicit keyboard browsing', async () => {
    await open();
    await windowState({ recordsBrowsing: false });
    const selections = calls('clipboard_details_select').length;
    fireEvent.mouseMove(row('second'), { clientY: 60 });
    fireEvent.focus(row('second').querySelector('button')!);
    expect(calls('clipboard_details_select')).toHaveLength(selections);
    expect(bridge.snapshot.window.clipboardDetailId).toBe('first');
    fireEvent.keyDown(row('first').querySelector('button')!, { key: 'ArrowDown' });
    await waitFor(() => expect(bridge.snapshot.window.clipboardDetailId).toBe('second'));
    expect(bridge.snapshot.window.recordsBrowsing).toBe(true);
    fireEvent.mouseMove(row('first'), { clientY: 30 });
    await waitFor(() => expect(bridge.snapshot.window.clipboardDetailId).toBe('first'));
  });

  it('keeps image details unchanged on pointer entry and follows actual movement', async () => {
    records[2] = { ...records[2], id: 'image-text', kind: 'image', text: 'Synthetic OCR image', ocrText: 'Synthetic OCR image' };
    await open();
    const selections = calls('clipboard_details_select').length;
    fireEvent.mouseEnter(row('image-text'));
    expect(calls('clipboard_details_select')).toHaveLength(selections);
    expect(bridge.snapshot.window.clipboardDetailId).toBe('first');
    fireEvent.mouseMove(row('image-text'));
    await waitFor(() => expect(bridge.snapshot.window.clipboardDetailId).toBe('image-text'));
    expect(within(pane()).queryByRole('button', { name: 'Translate' })).toBeNull();
    fireEvent.click(await within(pane()).findByRole('tab', { name: 'Text' }));
    fireEvent.click(await within(pane()).findByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(calls('clipboard_record_process').at(-1)?.[1]).toEqual({ recordId: 'image-text', action: 'translate' }));
    fireEvent.focus(row('first').querySelector('button')!);
    await waitFor(() => expect(bridge.snapshot.window.clipboardDetailId).toBe('first'));
  });

  it('keeps visual and accessible selection aligned when hover changes the detail', async () => {
    await open();
    fireEvent.focus(row('first').querySelector('button')!);
    fireEvent.mouseMove(row('second'));
    await waitFor(() => expect(row('second').classList.contains('selected')).toBe(true));
    expect(row('second').querySelector('button')?.getAttribute('aria-pressed')).toBe('true');
    expect(row('first').querySelector('button')?.getAttribute('aria-pressed')).toBe('false');
  });

  it('follows pointer movement across records after expanding details with Space and collapses on second Space', async () => {
    const { shortcuts } = bridge.snapshot.clipboardControls;
    bridge.snapshot.clipboardControls = {
      ...bridge.snapshot.clipboardControls,
      shortcuts: { ...shortcuts, preview: { enabled: true, binding: { code: 'Space', modifiers: [] } } },
    };
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());
    act(() => row('first').querySelector<HTMLButtonElement>('.history-row-select')!.focus());
    fireEvent.keyDown(document.activeElement!, { key: ' ', code: 'Space' });
    await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(first().text));
    expect(bridge.snapshot.window.recordsBrowsing).toBe(true);

    fireEvent.mouseMove(row('second'), { clientX: 40, clientY: 80 });
    await waitFor(() => expect(within(pane()).getByText('Second text')).toBeTruthy());
    expect(bridge.snapshot.window.clipboardDetailId).toBe('second');

    fireEvent.mouseMove(row('pinned'), { clientX: 40, clientY: 20 });
    await waitFor(() => expect(within(pane()).getByText('Pinned text')).toBeTruthy());
    expect(bridge.snapshot.window.clipboardDetailId).toBe('pinned');

    fireEvent.keyDown(document.activeElement!, { key: ' ', code: 'Space' });
    await waitFor(() => expect(bridge.snapshot.window.clipboardDetailVisible).toBe(false));
  });

  it('follows pointer movement even when programmatic row focus does not emit a focus event', async () => {
    await open();
    const firstButton = row('first').querySelector<HTMLButtonElement>('.history-row-select')!;
    const secondButton = row('second').querySelector<HTMLButtonElement>('.history-row-select')!;
    act(() => firstButton.focus());
    const silentFocus = vi.spyOn(secondButton, 'focus').mockImplementation(() => {});
    try {
      fireEvent.mouseMove(row('second'), { clientX: 40, clientY: 90 });
      await flushFrames();
      await waitFor(() => expect(within(pane()).getByText('Second text')).toBeTruthy());
      expect(bridge.snapshot.window.clipboardDetailId).toBe('second');
    } finally {
      silentFocus.mockRestore();
    }
  });

  it('keeps marks available during processing without releasing its processing guard', async () => {
    const original = bridge.invoke.getMockImplementation()!;
    let finish!: () => void;
    bridge.invoke.mockImplementation((name,args) => name === 'clipboard_record_process' ? new Promise<void>((resolve)=>{finish=resolve;}) : original(name,args));
    direct();
    const translate = await within(pane()).findByRole('button', {name:'Translate'});
    fireEvent.click(translate);
    expect(translate).toHaveProperty('disabled',true);
    expect(within(pane()).getByRole('button',{name:'Delete'})).toHaveProperty('disabled',true);
    const favorite = within(pane()).getByRole('button',{name:'Tag'});
    expect(favorite).toHaveProperty('disabled',false);
    expect(within(pane()).getByRole('button',{name:'Note'})).toHaveProperty('disabled',false);
    await act(async()=>fireEvent.click(favorite));
    expect(translate).toHaveProperty('disabled',true);
    fireEvent.click(translate);
    expect(calls('clipboard_record_process')).toHaveLength(1);
    await act(async()=>finish());
    expect(translate).toHaveProperty('disabled',false);
  });

  it('leaves native Copy of selected detail text alone without hiding the window', async () => {
    await open();
    expectNoCopyButtons();
    const rowButton = row('first').querySelector<HTMLButtonElement>('.history-row-select')!;
    rowButton.focus();
    const text = pane().querySelector('.clipboard-detail-text')!;
    const selection = document.getSelection()!;
    const range = document.createRange();
    range.selectNodeContents(text);
    selection.removeAllRanges();
    selection.addRange(range);
    try {
      expect(document.activeElement).toBe(rowButton);
      expect(selection.toString()).toBe(first().text);
      expect(fireEvent.keyDown(rowButton, { key: 'c', code: 'KeyC', metaKey: true })).toBe(true);
      expect(fireEvent.copy(text)).toBe(true);
      expect(calls('clipboard_record_use')).toHaveLength(0);
      expect(calls('clipboard_record_copy')).toHaveLength(0);
      expect(calls('clipboard_text_copy')).toHaveLength(0);
    } finally {
      selection.removeAllRanges();
    }
    expect(calls('window_hide')).toHaveLength(0);
    expect(bridge.snapshot.window.clipboardDetailVisible).toBe(true);
  });

  it('expands the first unpinned record, keeps full text and source name, and adds Note after text actions', async () => {
    await open();
    expect(bridge.snapshot.window.clipboardDetailId).toBe('first');
    expect(row('first').classList.contains('selected')).toBe(true);
    expect(row('pinned').classList.contains('selected')).toBe(false);
    expect(document.querySelector<HTMLElement>('.translation-panel')).toBeNull();
    expect(within(pane()).getByText('An application with its complete long name')).toBeTruthy();
    expect(within(pane()).getByText('1,200')).toBeTruthy();
    expect(within(pane()).queryByText('Dimensions')).toBeNull();
    expect(within(pane()).queryByText('Size')).toBeNull();
    expect(row('first').querySelector('.history-row-heading')).toBeNull();
    expect(row('first').querySelector('.history-row-actions')).toBeNull();
    expect(row('first').querySelector('time')).toBeNull();
    await waitFor(() => expect([...pane().querySelectorAll('.clipboard-detail-toolbar [data-action]')].map((button) => (button as HTMLElement).dataset.action)).toEqual(['translate', 'paste', 'copy', 'note', 'favorite', 'pin', 'delete']));
    expect(within(pane()).queryByRole('button', { name: 'Extract text' })).toBeNull();
    expect(within(pane()).getByRole('button', { name: 'Note' }).querySelector('.history-symbol')).toBeTruthy();
  });

  it('follows hover and keyboard focus without pasting, keeps preview on leave, and preserves the keyboard target on details reopen', async () => {
    await open();
    fireEvent.mouseMove(row('second'));
    await waitFor(() => expect(within(pane()).getByText('Second text')).toBeTruthy());
    expect(row('second').classList.contains('selected')).toBe(true);
    fireEvent.mouseLeave(row('second'));
    expect(bridge.snapshot.window.clipboardDetailId).toBe('second');
    expect(calls('clipboard_record_use')).toHaveLength(0);
    fireEvent.focus(row('pinned').querySelector('button')!);
    await waitFor(() => expect(within(pane()).getByText('Pinned text')).toBeTruthy());
    fireEvent.click(screen.getByRole('button', { name: 'Collapse preview' }));
    await waitFor(() => expect(bridge.snapshot.window.clipboardDetailVisible).toBe(false));
    fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
    await waitFor(() => expect(bridge.snapshot.window.clipboardDetailId).toBe('pinned'));
  });

  it('drops conditional detail actions immediately while sliding between records', async () => {
    records[2] = { ...records[2], kind: 'files', text: '[]', characterCount: null, size: null, files: [{ path: '/tmp/a.txt', name: 'a.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null }] };
    await open();
    expect(within(pane()).getByRole('button', { name: 'Translate' })).toBeTruthy();
    fireEvent.mouseMove(row('second'));
    await waitFor(() => expect(within(pane()).getByText('a.txt')).toBeTruthy());
    expect(within(pane()).queryByRole('button', { name: 'Translate' })).toBeNull();
    expect(within(pane()).queryByRole('button', { name: 'Show QR Code' })).toBeNull();
    expect(within(pane()).queryByRole('button', { name: 'Show in Finder' })).toBeNull();
    expect(within(pane()).getByRole('button', { name: 'Open' })).toBeTruthy();
    expect(within(pane()).getByRole('button', { name: 'Open: a.txt' })).toBeTruthy();
    expect(pane().querySelectorAll('[data-action="delete"]')).toHaveLength(1);
    expect(pane().querySelectorAll('.history-action:not([aria-hidden="true"])')).toHaveLength(7);
    await waitFor(() => expect(pane().querySelectorAll('.history-action')).toHaveLength(7));
  });

  it('disables every retained detail action while a new record loads and delays the shared activity beam', async () => {
    let resolve!: (value: ClipboardDetailData) => void;
    fetchDetail = (id) => id === 'second' ? new Promise((done) => { resolve = done; }) : Promise.resolve(structuredClone(records.find((record) => record.id === id)!));
    await open();
    const translateBeforeSwitch = await within(pane()).findByRole('button', { name: 'Translate' });
    const stable = ['Note', 'Tag', 'Pin', 'Delete'].map((name) => within(pane()).getByRole('button', { name }));
    const viewport = pane().querySelector('.history-viewport');
    fireEvent.mouseMove(row('second'));
    await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')).toBeNull());
    expect(pane().getAttribute('data-switching')).toBe('true');
    const beam = within(pane()).getByRole('progressbar', { name: 'Working' });
    expect(beam.getAttribute('data-visible')).toBe('false');
    // Conditional actions from the previous record stay retained and disabled during cold switch (no exit-then-reenter twitch).
    expect(translateBeforeSwitch.isConnected).toBe(true);
    expect(translateBeforeSwitch).toHaveProperty('disabled', true);
    for (const button of within(pane()).getAllByRole('button')) expect(button).toHaveProperty('disabled', true);
    await waitFor(() => expect(beam.getAttribute('data-visible')).toBe('true'));
    expect(pane().querySelector('.history-viewport')).toBe(viewport);
    expect(stable.map((button) => button.isConnected)).toEqual([true, true, true, true]);
    stable.forEach((button, index) => expect(within(pane()).getByRole('button', { name: ['Note', 'Tag', 'Pin', 'Delete'][index] })).toBe(button));
    expect([...pane().querySelectorAll('[data-action]')].slice(-4).map((el) => (el as HTMLElement).dataset.action)).toEqual(['note', 'favorite', 'pin', 'delete']);
    fireEvent.click(stable[0]);
    expect(calls('clipboard_note_open')).toHaveLength(0);
    await act(async () => resolve(structuredClone(records.find((record) => record.id === 'second')!)));
    await waitFor(() => expect(within(pane()).getByText('Second text')).toBeTruthy());
    expect(pane().getAttribute('data-switching')).toBeNull();
    expect(within(pane()).queryByRole('progressbar')).toBeNull();
    expect(within(pane()).getByRole('button', { name: 'Note' })).toHaveProperty('disabled', false);
  });

  it('ignores an old detail response after moving to another record or hiding', async () => {
    let resolve!: (value: ClipboardDetailData) => void;
    fetchDetail = (id) => id === 'first' ? new Promise((done) => { resolve = done; }) : Promise.resolve(records.find((record) => record.id === id)!);
    await mount('clipboard');
    fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
    await waitFor(() => expect(resolve).toBeTypeOf('function'));
    fireEvent.mouseMove(row('second'));
    await waitFor(() => expect(within(pane()).getByText('Second text')).toBeTruthy());
    await act(async () => resolve(first()));
    expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Second text');
    await windowState({ clipboardDetailVisible: false, rightExtent: 0 });
    expect(document.querySelector('.clipboard-detail-content')).toBeNull();
  });

  it('refreshes favorite and pin state from events and opens Note inside the detail pane', async () => {
    await open();
    const remove = within(pane()).getByRole('button', { name: 'Delete' });
    fireEvent.click(within(pane()).getByRole('button', { name: 'Tag' }));
    await waitFor(() => expect(within(pane()).getByRole('button', { name: 'Tag', pressed: true })).toBeTruthy());
    expect(within(pane()).getByRole('button', { name: 'Delete' })).toBe(remove);
    expect(remove).toHaveProperty('disabled', false);
    fireEvent.mouseMove(row('pinned'));
    await waitFor(() => expect(within(pane()).getByText('Pinned text')).toBeTruthy());
    expect(within(pane()).getByRole('button', { name: 'Delete' })).toHaveProperty('disabled', false);
    fireEvent.click(within(pane()).getByRole('button', { name: 'Note' }));
    const dialog = await screen.findByRole('dialog', { name: 'Note' });
    const layer = dialog.closest('.clipboard-editor-layer');
    expect(layer?.classList.contains('scoped')).toBe(true);
    expect(layer?.parentElement).toBe(pane().closest('.clipboard-detail-slot'));
    await waitFor(() => expect(pane().hasAttribute('inert')).toBe(true));
    expect(calls('clipboard_note_open')).toHaveLength(0);
    expect(calls('records_editor_set').at(-1)?.[1]).toEqual({ dirty: false, open: true });
    expect(screen.getByRole('textbox', { name: 'Content' })).toHaveProperty('value', 'Pinned text');
    fireEvent.keyDown(dialog, { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Note' })).toBeNull());
    await waitFor(() => expect(pane().hasAttribute('inert')).toBe(false));
    expect(document.activeElement).toBe(within(pane()).getByRole('button', { name: 'Note' }));
  });

  it('opens the existing editor when a note request arrives while the list is temporarily hidden', async () => {
    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());
    await windowState({ clipboardVisible: false, clipboardDetailVisible: true, clipboardDetailId: 'first' });
    await emit('clipboard_note_requested', 'first');
    await windowState({ clipboardVisible: true });
    expect(await screen.findByRole('dialog', { name: 'Note' })).toBeTruthy();
    expect(screen.getByRole('textbox', { name: 'Content' })).toHaveProperty('value', first().text);
  });

  it.each([['image-unknown', 'unindexed', false], ['image-text', 'indexed', true], ['image-blank', 'empty', false]] as const)('uses stored status without probing %s and exposes Translate only in Text view', async (id, imageIndexStatus, hasText) => {
    records[1] = {
      ...first(),
      id,
      kind: 'image',
      text: 'Image',
      imageIndexStatus,
      ocrText: hasText ? 'Stored OCR text' : undefined,
      width: 2400,
      height: 1600,
      characterCount: null,
      size: 1536 * 1024,
    };
    bridge.snapshot.window.clipboardDetailId = id;
    bridge.snapshot.window.clipboardDetailVisible = true;
    render(<ClipboardDetail snapshot={bridge.snapshot} native t={translator('en')} command={vi.fn()} activity={vi.fn()} />);
    await waitFor(() => expect(within(pane()).getByText('2400 × 1600 · 1.5 MB')).toBeTruthy());
    await act(async () => {});
    expect(calls('clipboard_record_has_text')).toHaveLength(0);
    expect(calls('clipboard_record_process')).toHaveLength(0);
    expect(within(pane()).queryByRole('button', { name: 'Extract text' })).toBeNull();
    expect(within(pane()).queryByRole('button', { name: 'Translate' })).toBeNull();
    expect(within(pane()).queryByText('Characters')).toBeNull();
    expect(within(pane()).getByText('Size')).toBeTruthy();
    expect(within(pane()).queryByText('Dimensions')).toBeNull();
    if (hasText) {
      fireEvent.click(within(pane()).getByRole('tab', { name: 'Text' }));
      expect(await within(pane()).findByRole('button', { name: 'Translate' })).toBeTruthy();
      const actions = [...pane().querySelectorAll('[data-action]')].map((element) => (element as HTMLElement).dataset.action);
      expect(actions.indexOf('paste')).toBe(actions.indexOf('translate') + 1);
      expect(actions.indexOf('copy')).toBe(actions.indexOf('paste') + 1);
      expect(actions.indexOf('note')).toBe(actions.indexOf('copy') + 1);
    } else {
      expect(within(pane()).getByRole('tablist', { name: 'Image view' })).toBeTruthy();
      if (imageIndexStatus === 'empty') {
        fireEvent.click(within(pane()).getByRole('tab', { name: 'Text' }));
        expect(await within(pane()).findByText('No text recognized in this image')).toBeTruthy();
        expect(calls('clipboard_image_text_extract')).toHaveLength(0);
        expect(within(pane()).getByRole('tablist', { name: 'Image view' })).toBeTruthy();
        expect(within(pane()).queryByRole('button', { name: 'Copy' })).toBeNull();
        expect(within(pane()).queryByRole('button', { name: 'Paste' })).toBeNull();
        expect(within(pane()).queryByRole('button', { name: 'Translate' })).toBeNull();
        expect(within(pane()).getByRole('button', { name: 'Tag' })).toBeTruthy();
        expect(within(pane()).getByRole('button', { name: 'Pin' })).toBeTruthy();
      }
    }
  });

  it('extracts unindexed image text on demand in Text tab, handles empty results without hiding the tab, and supports retry on failure', async () => {
    records[1] = { ...first(), kind: 'image', imageIndexStatus: 'unindexed', ocrText: undefined };
    let mode: 'fail' | 'empty' | 'text' = 'fail';
    const baseInvoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'clipboard_image_text_extract') {
        if (mode === 'fail') throw 'ocr_timeout';
        if (mode === 'empty') return '';
        return 'On-demand recognized text';
      }
      return baseInvoke(name, args);
    });
    direct();
    await waitFor(() => expect(pane().querySelector('.clipboard-image-preview')).not.toBeNull());
    fireEvent.click(within(pane()).getByRole('tab', { name: 'Text' }));
    expect(await within(pane()).findByText('Could not recognize image text')).toBeTruthy();
    expect(within(pane()).getByRole('tablist', { name: 'Image view' })).toBeTruthy();
    expect(within(pane()).queryByRole('button', { name: 'Copy' })).toBeNull();
    expect(within(pane()).queryByRole('button', { name: 'Paste' })).toBeNull();
    expect(within(pane()).queryByRole('button', { name: 'Translate' })).toBeNull();

    mode = 'empty';
    fireEvent.click(within(pane()).getByRole('button', { name: 'Retry' }));
    expect(await within(pane()).findByText('No text recognized in this image')).toBeTruthy();
    expect(within(pane()).getByRole('tablist', { name: 'Image view' })).toBeTruthy();
    expect(within(pane()).queryByRole('button', { name: 'Copy' })).toBeNull();
    expect(within(pane()).queryByRole('button', { name: 'Paste' })).toBeNull();
    expect(within(pane()).queryByRole('button', { name: 'Translate' })).toBeNull();

    // Switching back to Image restores image Copy/Paste actions.
    fireEvent.click(within(pane()).getByRole('tab', { name: 'Image' }));
    expect(await within(pane()).findByRole('button', { name: 'Copy' })).toBeTruthy();
    expect(within(pane()).getByRole('button', { name: 'Paste' })).toBeTruthy();

    // Switching to another unindexed image and clicking Text extracts and displays recognized text + Copy/Paste/Translate.
    mode = 'text';
    records[0] = { ...records[0], id: 'second-img', kind: 'image', imageIndexStatus: 'unindexed', ocrText: undefined };
    bridge.snapshot.window.clipboardDetailId = 'second-img';
    render(<ClipboardDetail snapshot={{ ...bridge.snapshot, window: { ...bridge.snapshot.window, clipboardDetailId: 'second-img' } }} native t={translator('en')} command={vi.fn()} activity={vi.fn()} />);
    const panes = document.querySelectorAll('.clipboard-detail');
    const secondPane = panes[panes.length - 1] as HTMLElement;
    await waitFor(() => expect(secondPane.querySelector('.clipboard-image-preview')).not.toBeNull());
    fireEvent.click(within(secondPane).getByRole('tab', { name: 'Text' }));
    expect(await within(secondPane).findByText('On-demand recognized text')).toBeTruthy();
    expect(within(secondPane).getByRole('button', { name: 'Copy' })).toBeTruthy();
    expect(within(secondPane).getByRole('button', { name: 'Paste' })).toBeTruthy();
    expect(within(secondPane).getByRole('button', { name: 'Translate' })).toBeTruthy();
  });

  it('keeps image detail free of Translate until Text view and stays silent on ocr_no_text', async () => {
    records[1] = { ...first(), kind: 'image', imageIndexStatus: 'indexed', ocrText: 'Transient OCR' };
    const invoke = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => {
      if (name === 'clipboard_record_process') throw 'ocr_no_text';
      return invoke(name, args);
    });
    direct();
    await waitFor(() => expect(pane().querySelector('.clipboard-image-preview')).not.toBeNull());
    expect(within(pane()).queryByRole('button', { name: 'Translate' })).toBeNull();
    fireEvent.click(within(pane()).getByRole('tab', { name: 'Text' }));
    fireEvent.click(await within(pane()).findByRole('button', { name: 'Translate' }));
    await waitFor(() => expect(calls('clipboard_record_process')).toHaveLength(1));
    expect(within(pane()).queryByRole('button', { name: 'Extract text' })).toBeNull();
    expect(within(pane()).queryByText('No text recognized')).toBeNull();
    expect(within(pane()).queryByText('未识别到文字')).toBeNull();
    expect(calls('clipboard_record_process').map(([, args]) => args)).toEqual([{ recordId: 'first', action: 'translate' }]);
    expect(calls('clipboard_record_use')).toHaveLength(0);
  });

  it('shows every file and only count metadata for multi-file records', async () => {
    records[1] = { ...first(), kind: 'files', text: '[]', characterCount: null, size: 1536 * 1024, files: Array.from({ length: 5 }, (_, i) => ({ path: `/tmp/file-${i}.txt`, name: `file-${i}.txt`, exists: true, isDir: false, isImage: false, iconDataUrl: null })) };
    direct();
    await waitFor(() => expect(pane().querySelectorAll('.clipboard-file')).toHaveLength(5));
    expect(within(pane()).getByText('Count')).toBeTruthy();
    expect(pane().querySelector('.clipboard-detail-metadata [data-meta="count"] > span:last-child')?.textContent).toBe('5');
    expect(pane().querySelector('.clipboard-detail-metadata [data-meta="size"]')).toBeNull();
    expect(pane().querySelectorAll('[title]')).toHaveLength(0);
    expect(within(pane()).queryByText('Size')).toBeNull();
    expect(within(pane()).queryByText('Characters')).toBeNull();
    expect(within(pane()).queryByRole('button', { name: 'Extract text' })).toBeNull();
  });

  it('asks before deleting a pinned detail record, focuses Delete for direct Enter, and respects Tab to Cancel or Escape', async () => {
    const user = (await import('@testing-library/user-event')).default.setup();
    first().isPinned = true;
    direct();
    fireEvent.click(await within(pane()).findByRole('button', { name: 'Delete' }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
    expect(dialog.textContent).toContain('This record is pinned and cannot be recovered once deleted.');
    const cancelBtn = within(dialog).getByRole('button', { name: 'Cancel' });
    const deleteBtn = within(dialog).getByRole('button', { name: 'Delete' });
    expect(document.activeElement).toBe(deleteBtn);
    expect(cancelBtn.querySelector('kbd')?.textContent).toBe('Esc');
    expect(deleteBtn.querySelector('kbd')?.textContent).toBe('↵');

    // Modified Enter (⌘↵) must NOT confirm deletion; Tab wraps to Cancel where Enter dismisses cleanly.
    fireEvent.keyDown(dialog, { key: 'Enter', code: 'Enter', metaKey: true });
    expect(calls('clipboard_record_update')).toHaveLength(0);
    await user.tab();
    expect(document.activeElement).toBe(cancelBtn);
    await user.keyboard('{Enter}');
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(calls('clipboard_record_update')).toHaveLength(0);

    // Escape also dismisses cleanly without deleting.
    fireEvent.click(within(pane()).getByRole('button', { name: 'Delete' }));
    fireEvent.keyDown(await screen.findByRole('alertdialog'), { key: 'Escape', code: 'Escape' });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    expect(calls('clipboard_record_update')).toHaveLength(0);

    // Reopening focuses Delete directly so pressing Enter immediately confirms deletion.
    fireEvent.click(within(pane()).getByRole('button', { name: 'Delete' }));
    const reopened = await screen.findByRole('alertdialog');
    expect(document.activeElement).toBe(within(reopened).getByRole('button', { name: 'Delete' }));
    await user.keyboard('{Enter}');
    await waitFor(() => expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'delete' }));
  });

  it.each([
    ['Translate', 'clipboard_record_process', { recordId: 'first', action: 'translate' }],
    ['Pin', 'clipboard_record_update', { recordId: 'first', action: 'pin' }],
    ['Delete', 'clipboard_record_update', { recordId: 'first', action: 'delete' }],
  ] as const)('executes the detail %s action for the displayed complete record', async (label, name, args) => {
    direct();
    const button = await within(pane()).findByRole('button', { name: label });
    fireEvent.click(button);
    await waitFor(() => expect(calls(name).at(-1)?.[1]).toEqual(args));
  });

  it('shows the detail scrollbar on keyboard focus or scroll, then hides after idle', async () => {
    direct();
    await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(first().text));
    const scroller = pane().querySelector('.history-list')!;
    Object.defineProperties(scroller, { clientHeight: { value: 100, configurable: true }, scrollHeight: { value: 1000, configurable: true } });
    fireEvent.scroll(scroller);
    const bar = within(pane()).getByRole('scrollbar');
    expect(bar.classList.contains('visible')).toBe(false);
    fireEvent.pointerMove(bar);
    expect(bar.classList.contains('visible')).toBe(false);
    fireEvent.focus(bar);
    expect(bar.classList.contains('visible')).toBe(true);
    fireEvent.blur(bar);
    await waitFor(() => expect(bar.classList.contains('visible')).toBe(false), { timeout: 1600 });
    fireEvent.wheel(scroller);
    expect(bar.classList.contains('visible')).toBe(true);
    await waitFor(() => expect(bar.classList.contains('visible')).toBe(false), { timeout: 1600 });
  });

  it('offers Retry after a transient detail error and recovers the selected record', async () => {
    fetchDetail = async () => { throw 'storage_worker'; };
    direct();
    expect(await within(pane()).findByRole('alert')).toHaveProperty('textContent', 'Unable to load this record. Try again.Retry');
    fetchDetail = async () => structuredClone(first());
    fireEvent.click(within(pane()).getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(first().text));
    expect(within(pane()).queryByRole('alert')).toBeNull();
    expect(within(pane()).queryByRole('progressbar')).toBeNull();
  });

  it('rejects a late Retry response after changing the selected record', async () => {
    await open();
    fetchDetail = async () => { throw new Error('storage_worker'); };
    await emit('clipboard_changed', 2);
    const retry = await within(pane()).findByRole('button', { name: 'Retry' });
    let resolve!: (value: ClipboardDetailData) => void;
    fetchDetail = (id) => id === 'first' ? new Promise((done) => { resolve = done; }) : Promise.resolve(structuredClone(records.find((record) => record.id === id)!));
    fireEvent.click(retry);
    await waitFor(() => expect(resolve).toBeTypeOf('function'));
    fireEvent.mouseMove(row('second'));
    await waitFor(() => expect(within(pane()).getByText('Second text')).toBeTruthy());
    await act(async () => resolve(structuredClone(first())));
    expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Second text');
  });

  it('reestablishes a failed detail subscription on Retry', async () => {
    const subscribe = vi.mocked(listen).getMockImplementation()!;
    let fail = true;
    vi.mocked(listen).mockImplementation((event, handler, options) => {
      if (event === 'clipboard_changed' && fail) {
        fail = false;
        return Promise.reject(new Error('subscription_failed'));
      }
      return subscribe(event, handler, options);
    });
    direct();
    fireEvent.click(await within(pane()).findByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(first().text));
    expect(bridge.listeners.get('clipboard_changed')?.size).toBe(1);
  });

  it.each([new Error('not_found'), 'not_found'])('shows unavailable instead of stale content after deletion (%s), and handles Escape', async (error) => {
    direct();
    await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(first().text));
    fetchDetail = async () => { throw error; };
    await emit('clipboard_changed', 2);
    expect(await within(pane()).findByRole('alert')).toHaveProperty('textContent', 'This record is unavailable.');
    expect(pane().querySelector('.clipboard-detail-content')).toBeNull();
    expect(within(pane()).queryByRole('button', { name: 'Retry' })).toBeNull();
    fireEvent.keyDown(document.body, { key: 'Escape', shiftKey: true });
    fireEvent.keyDown(document.body, { key: 'W', code: 'KeyW', metaKey: true, shiftKey: true });
    fireEvent.keyDown(document.body, { key: 'w', code: 'KeyW', metaKey: true });
    fireEvent.keyDown(document.body, { key: 'Escape', repeat: true });
    expect(calls('window_hide')).toHaveLength(0);
    fireEvent.keyDown(document.body, { key: 'Escape' });
    expect(calls('window_hide').at(-1)?.[1]).toEqual({ region: 'clipboard' });
  });
});

it('reveals only the chosen file and stays silent when it disappears after loading details', async () => {
  Object.assign(first(), { kind: 'files', files: ['/tmp/a.txt', '/tmp/b.txt'].map((path) => ({
    path, name: path.slice(5), exists: true, isDir: false, isImage: false, iconDataUrl: null,
  })) });
  const original = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_open_target') throw 'clipboard_file_missing';
    return original(name, args);
  });
  const feedbackKinds: string[] = [];
  const onFeedback = (event: Event) => {
    feedbackKinds.push((event as CustomEvent<string>).detail);
  };
  window.addEventListener('nami:clipboard-feedback', onFeedback);
  try {
    direct();
    const openButton = await within(pane()).findByRole('button', { name: 'Open: b.txt' });
    await act(async () => { fireEvent.click(openButton); });
    expect(calls('clipboard_open_target').at(-1)?.[1]).toEqual({ recordId: 'first', execute: true, fileIndex: 1 });
    expect(pane().querySelector('.record-feedback')).toBeNull();
    expect(within(pane()).queryByText('The original file was moved or deleted and cannot be located')).toBeNull();
    expect(feedbackKinds).toEqual(['copyFileMissing']);
  } finally {
    window.removeEventListener('nami:clipboard-feedback', onFeedback);
  }
});

it('renders L1 visual cues in the detail pane without altering exact textContent', async () => {
  first().text = '  #0ea5e9  ';
  direct();
  await waitFor(() => expect(pane().querySelector<HTMLElement>('.clipboard-detail-text')?.dataset.contentKind).toBe('color'));
  const textNode = pane().querySelector<HTMLElement>('.clipboard-detail-text')!;
  expect(textNode.textContent).toBe('  #0ea5e9  ');
  expect(textNode.querySelector('.clipboard-color-swatch')).toBeNull();
  expect(textNode.closest('.clipboard-smart-text-card')).toBeNull();
  const colorCard = pane().querySelector<HTMLElement>('.clipboard-smart-color')!;
  expect(colorCard).toBeTruthy();
  expect(textNode.compareDocumentPosition(colorCard) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

  first().text = 'const sum = (a: number, b: number) => a + b;';
  await emit('clipboard_changed', 2);
  await waitFor(() => expect(pane().querySelector<HTMLElement>('.clipboard-detail-text')?.dataset.contentKind).toBe('code'));
  expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(first().text);
});

it('toggles details closed with the default preview key when focus is inside the detail pane', async () => {
  await open();
  const note = await within(pane()).findByRole('button', { name: 'Note' });
  act(() => note.focus());
  expect(fireEvent.keyDown(note, { key: ' ', code: 'Space' })).toBe(false);
  await waitFor(() => expect(screen.queryByRole('region', { name: 'Clipboard preview' })).toBeNull());
  expect(document.activeElement).toBe(row('first').querySelector('.history-row-select'));
});

it('always previews text records as plain text even when rich formatting exists, without copy buttons or format toggles', async () => {
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_record_detail') {
      const { recordId } = args as { recordId: string };
      const record = first();
      if (recordId === record.id) {
        return {
          ...record,
          text: 'Hello Rich <script>window.__xss=1</script> 中文正常显示',
          hasRichText: true,
          width: null,
          height: null,
          size: null,
          characterCount: 49,
          files: [],
        };
      }
    }
    return baseInvoke(name, args);
  });

  direct();
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Hello Rich <script>window.__xss=1</script> 中文正常显示'));
  expect(pane().querySelector('.clipboard-detail-rich')).toBeNull();
  expect(pane().querySelector('script')).toBeNull();
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="type"] > span:last-child')?.textContent).toBe('Text');
  expect(within(pane()).queryByRole('group', { name: 'Preview Format' })).toBeNull();
  expect(within(pane()).queryByRole('button', { name: 'Plain' })).toBeNull();
  expect(within(pane()).queryByRole('button', { name: 'Rich' })).toBeNull();
  expectNoCopyButtons();
  expect(calls('clipboard_record_use')).toHaveLength(0);
});

it('displays unified Text type label in the detail metadata footer for both plain and rich text', async () => {
  let hasRichText = true;
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_record_detail') {
      const record = first();
      return {
        ...record,
        hasRichText,
        files: [],
      };
    }
    return baseInvoke(name, args);
  });

  direct();
  const typeValue = () => pane().querySelector('.clipboard-detail-metadata [data-meta="type"] > span:last-child')?.textContent;
  await waitFor(() => expect(typeValue()).toBe('Text'));

  hasRichText = false;
  await emit('clipboard_changed', 2);
  await waitFor(() => {
    const metadataText = pane().querySelector('.clipboard-detail-metadata')?.textContent;
    expect(metadataText).toContain('Type');
    expect(metadataText).not.toContain('Format');
    expect(typeValue()).toBe('Text');
  });
});

it('keeps the original view and copy routing when JSON exceeds the formatting budget', async () => {
  const deep = '['.repeat(128) + '0' + ']'.repeat(128);
  first().text = deep;
  bridge.snapshot.capabilities.nativeHistory = true;
  direct();
  const pretty = await within(pane()).findByRole('tab', { name: 'Pretty' });
  fireEvent.click(pretty);
  expect(within(pane()).getByRole('tab', { name: 'Raw' }).getAttribute('aria-selected')).toBe('true');
  expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(deep);
  expect(calls('clipboard_detail_derived_set')).toHaveLength(0);
});

it('renders L2 color, JSON, and timestamp views in details without modifying the stored record', async () => {
  // Color displays bare raw color text above the horizontal color card without inline 12px swatch.
  first().text = '#0ea5e9';
  const rendered = direct();
  expect(await within(pane()).findByText('rgb(14, 165, 233)')).toBeTruthy();
  const colorCard = pane().querySelector<HTMLElement>('.clipboard-smart-color')!;
  const color = within(colorCard);
  expect(color.getByText('#0EA5E9')).toBeTruthy();
  expect(color.getByText('hsl(199, 89%, 48%)')).toBeTruthy();
  const colorTextNode = pane().querySelector<HTMLElement>('.clipboard-detail-text')!;
  expect(colorTextNode.textContent).toBe('#0ea5e9');
  expect(colorTextNode.closest('.clipboard-smart-text-card')).toBeNull();
  expect(pane().querySelector('.clipboard-smart-text-card')).toBeNull();
  expect(pane().querySelector('.clipboard-color-swatch')).toBeNull();
  expect(colorTextNode.compareDocumentPosition(colorCard) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(color.getByRole('button', { name: 'Copy HEX' })).toBeTruthy();
  expect(color.getByRole('button', { name: 'Copy RGB' })).toBeTruthy();
  expect(color.getByRole('button', { name: 'Copy HSL' })).toBeTruthy();

  // JSON defaults to raw text with top-left Raw | Pretty | Minified tabs and resets to Raw when switching records.
  const originalJson = '{"b": 2, "a": 1}';
  const formattedJson = '{\n  "b": 2,\n  "a": 1\n}';
  const minifiedJson = '{"b":2,"a":1}';
  first().text = originalJson;
  await emit('clipboard_changed', 2);
  const detailText = () => pane().querySelector<HTMLElement>('.clipboard-detail-text');
  await waitFor(() => expect(detailText()?.textContent).toBe(originalJson));
  expect(detailText()?.dataset.contentKind).toBe('json');
  expect(detailText()?.closest('.clipboard-smart-text-card')).toBeNull();
  const jsonTablist = pane().querySelector<HTMLElement>('.clipboard-detail-toolbar > .clipboard-detail-mode');
  expect(jsonTablist).not.toBeNull();
  expect(pane().querySelector('.clipboard-detail-content .clipboard-detail-mode')).toBeNull();
  expect([...jsonTablist!.querySelectorAll('[role="tab"]')].map((el) => el.textContent)).toEqual(['Raw', 'Pretty', 'Minified']);
  expect(within(jsonTablist!).getByRole('tab', { name: 'Raw' }).getAttribute('aria-selected')).toBe('true');
  fireEvent.click(within(jsonTablist!).getByRole('tab', { name: 'Pretty' }));
  await waitFor(() => expect(detailText()?.textContent).toBe(formattedJson));
  fireEvent.click(within(jsonTablist!).getByRole('tab', { name: 'Minified' }));
  await waitFor(() => expect(detailText()?.textContent).toBe(minifiedJson));
  expectNoCopyButtons();
  expect(within(pane().querySelector<HTMLElement>('.clipboard-detail-content')!).queryByRole('button', { name: 'Paste' })).toBeNull();

  // Switching to another JSON record resets back to Raw while keeping stored records untouched.
  records[2] = { ...records[2], kind: 'text', text: '{"x":10,"y":20}' };
  const rerenderDetail = (clipboardDetailId: string) => rendered.rerender(
    <ClipboardDetail
      snapshot={{ ...bridge.snapshot, window: { ...bridge.snapshot.window, clipboardDetailId } }}
      native
      t={translator('en')}
      command={async (name, args) => { await bridge.invoke(name, args); }}
      activity={vi.fn()}
    />,
  );
  rerenderDetail('second');
  await waitFor(() => expect(detailText()?.textContent).toBe('{"x":10,"y":20}'));
  expect(detailText()?.dataset.contentKind).toBe('json');
  expect(within(pane()).getByRole('tab', { name: 'Raw' }).getAttribute('aria-selected')).toBe('true');
  expectNoCopyButtons();
  expect(within(pane().querySelector<HTMLElement>('.clipboard-detail-content')!).queryByRole('button', { name: 'Paste' })).toBeNull();
  rerenderDetail('first');
  await waitFor(() => expect(detailText()?.textContent).toBe(originalJson));
  expect(first().text).toBe(originalJson);

  // Timestamp ISO and relative time remain visible, with row-level copy buttons on Local/ISO only.
  first().text = '1700000000';
  await emit('clipboard_changed', 3);
  expect(await within(pane()).findByText('2023-11-14T22:13:20.000Z')).toBeTruthy();
  expect(within(pane()).getByText('Relative')).toBeTruthy();
  expect(within(pane()).getByRole('button', { name: 'Copy Local' })).toBeTruthy();
  expect(within(pane()).getByRole('button', { name: 'Copy ISO' })).toBeTruthy();
  expect(within(pane()).queryByRole('button', { name: 'Copy Relative' })).toBeNull();

  // Bare URL stays inside the unified URL card with the Link row and its Copy Link button (no dividers, toolbar mode toggle, or QR code toggle).
  first().text = 'https://example.test/docs';
  await emit('clipboard_changed', 4);
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(first().text));
  expect(pane().querySelector('.clipboard-smart-url .clipboard-smart-url-source .clipboard-detail-text')?.textContent).toBe(first().text);
  expect([...pane().querySelectorAll('.clipboard-smart-url .clipboard-smart-key')].map((el) => el.textContent)).toEqual(['Link']);
  const bareUrlCopyBtn = within(pane().querySelector<HTMLElement>('.clipboard-smart-url [data-meta="source"]')!).getByRole('button', { name: 'Copy Link' });
  fireEvent.click(bareUrlCopyBtn);
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: first().text }));
  expect(bareUrlCopyBtn.classList.contains('record-copied')).toBe(true);
  expect(pane().querySelector('.clipboard-smart-url .clipboard-smart-divider')).toBeNull();
  expect(pane().querySelector('.clipboard-smart-bar')).toBeNull();
  expect(pane().querySelector('.clipboard-detail-toolbar .clipboard-detail-mode')).toBeNull();
  expect(within(pane()).queryByRole('button', { name: 'Show QR Code' })).toBeNull();
  expect(pane().querySelector('[data-action="qrcode"]')).toBeNull();

  // Ordinary plain text shows no smart cards at all.
  first().text = 'Plain meeting notes';
  await emit('clipboard_changed', 5);
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(first().text));
  expect(pane().querySelector('.clipboard-smart-card')).toBeNull();
});

it('shows image previews immediately but scans only a settled detail and ignores late QR results', async () => {
  vi.useFakeTimers();
  try {
    for (const record of records) record.kind = 'image';
    const original = bridge.invoke.getMockImplementation()!;
    let finishOld!: (value: string[]) => void;
    bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
      if (name !== 'clipboard_image_qr_codes') return original(name, args);
      return (args as { recordId: string }).recordId === 'second'
        ? new Promise<string[]>((resolve) => { finishOld = resolve; }) : ['current QR'];
    });
    const detail = (id: string, visible = true) => <ClipboardDetail native t={translator('en')} command={vi.fn()} activity={vi.fn()}
      snapshot={{ ...bridge.snapshot, window: { ...bridge.snapshot.window, clipboardDetailVisible: visible, clipboardDetailId: id } }} />;
    const advance = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
    const view = render(detail('first'));
    await act(async () => {});
    expect(pane().querySelector('.clipboard-image-preview')).not.toBeNull();
    await advance(100);
    view.rerender(detail('second'));
    await act(async () => {});
    await advance(100);
    expect(calls('clipboard_image_qr_codes')).toHaveLength(0);
    await advance(50);
    expect(calls('clipboard_image_qr_codes').map((call) => call[1])).toEqual([{ recordId: 'second' }]);
    view.rerender(detail('pinned'));
    await act(async () => {});
    await advance(150);
    expect(within(pane()).getByText('current QR')).toBeTruthy();
    await act(async () => finishOld(['obsolete QR']));
    expect(within(pane()).queryByText('obsolete QR')).toBeNull();
    view.rerender(detail('first'));
    await act(async () => {});
    view.rerender(detail('first', false));
    await advance(200);
    // Single image file records keep preview without triggering Vision QR scans.
    records[0] = { ...records[0], kind: 'files', files: [{ path: '/tmp/photo.png', name: 'photo.png', exists: true, isDir: false, isImage: true, iconDataUrl: null }] };
    view.rerender(detail('pinned', true));
    await act(async () => {});
    await advance(200);
    expect(pane().querySelector('.clipboard-image-preview')).not.toBeNull();
    expect(calls('clipboard_image_qr_codes').map((call) => call[1])).toEqual([{ recordId: 'second' }, { recordId: 'pinned' }]);
  } finally { vi.useRealTimers(); }
});

it('copies every detected image QR payload and opens only allowlisted links', async () => {
  records[1] = { ...first(), id: 'qr-img', kind: 'image', text: 'Image', imageIndexStatus: 'indexed', width: 400, height: 400, characterCount: null, size: 12_000 };
  bridge.snapshot.window.clipboardDetailId = 'qr-img';
  bridge.snapshot.window.clipboardDetailVisible = true;
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_image_qr_codes') return ['https://example.test/from-qr', 'plain-qr-payload'];
    if (name === 'clipboard_open_url' || name === 'clipboard_text_copy') return null;
    return baseInvoke(name, args);
  });
  render(<ClipboardDetail snapshot={bridge.snapshot} native t={translator('en')} command={vi.fn()} activity={vi.fn()} />);
  const linkRow = (await within(pane()).findByText('https://example.test/from-qr')).closest<HTMLElement>('.clipboard-smart-row')!;
  const plainRow = within(pane()).getByText('plain-qr-payload').closest<HTMLElement>('.clipboard-smart-row')!;
  const plainButtons = within(plainRow).getAllByRole('button');
  expect(plainButtons.map((button) => button.getAttribute('aria-label'))).toEqual(['Copy QR Code']);
  const linkButtons = within(linkRow).getAllByRole('button');
  expect(linkButtons.map((button) => button.getAttribute('aria-label'))).toEqual(['Copy QR Code', 'Open Link']);
  expect(calls('clipboard_open_url')).toHaveLength(0);
  fireEvent.click(plainButtons[0]);
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'plain-qr-payload' }));
  expect(plainButtons[0].classList.contains('record-copied')).toBe(true);
  fireEvent.click(linkButtons[0]);
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'https://example.test/from-qr' }));
  expect(linkButtons[0].classList.contains('record-copied')).toBe(true);
  fireEvent.click(linkButtons[1]);
  await waitFor(() => expect(calls('clipboard_open_url').at(-1)?.[1]).toEqual({ url: 'https://example.test/from-qr' }));
});

it('shows detail toolbar open-target actions for text links and paths while local files reveal inside their cards', async () => {
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_open_target') {
      const req = args as { execute: boolean; fileIndex?: number };
      if (!req.execute) {
        if (first().text.startsWith('https://')) return 'link';
        if (first().text.startsWith('/tmp/')) return 'file';
        return null;
      }
      return 'file';
    }
    return baseInvoke(name, args);
  });

  // Single existing local file shows Open directly left of Paste in the toolbar as well as inside its unified card, without OCR, Translate, or QR scan.
  Object.assign(first(), {
    kind: 'files',
    text: '["/tmp/photo.png"]',
    files: [{ path: '/tmp/photo.png', name: 'photo.png', exists: true, isDir: false, isImage: true, iconDataUrl: null }],
  });
  direct();
  const revealFileBtn = await within(pane()).findByRole('button', { name: 'Open: photo.png' });
  expect(revealFileBtn.closest('.history-row-actions')).toBeNull();
  const toolbarOpenFileBtn = within(pane()).getByRole('button', { name: 'Open' });
  expect(toolbarOpenFileBtn.closest('.history-row-actions')).toBeTruthy();
  const fileActionIds = [...pane().querySelectorAll('.clipboard-detail-toolbar [data-action]')].map((el) => (el as HTMLElement).dataset.action);
  expect(fileActionIds).toEqual(['openTarget', 'paste', 'copy', 'note', 'favorite', 'pin', 'delete']);
  expect(within(pane()).queryByRole('button', { name: 'Show in Finder' })).toBeNull();
  expect(within(pane()).queryByRole('button', { name: 'Translate' })).toBeNull();
  expect(within(pane()).queryByRole('button', { name: 'Extract text' })).toBeNull();
  expect(pane().querySelector('.clipboard-image-preview')).not.toBeNull();
  expect(calls('clipboard_image_qr_codes')).toHaveLength(0);
  expect(revealFileBtn.classList.contains('icon-button')).toBe(true);
  fireEvent.click(toolbarOpenFileBtn);
  await waitFor(() => expect(calls('clipboard_open_target').at(-1)?.[1]).toEqual({ recordId: 'first', execute: true, fileIndex: undefined }));
  fireEvent.click(revealFileBtn);
  await waitFor(() => expect(calls('clipboard_open_target').at(-1)?.[1]).toEqual({ recordId: 'first', execute: true, fileIndex: 0 }));

  // Missing single file disables its card open button and omits the toolbar open button.
  Object.assign(first(), {
    files: [{ path: '/tmp/missing.png', name: 'missing.png', exists: false, isDir: false, isImage: true, iconDataUrl: null }],
  });
  await emit('clipboard_changed', 2);
  const missingRevealBtn = await within(pane()).findByRole('button', { name: 'Open: missing.png' });
  expect((missingRevealBtn as HTMLButtonElement).disabled).toBe(true);
  expect(within(pane()).queryByRole('button', { name: 'Open' })).toBeNull();
  expect(within(pane()).queryByRole('button', { name: 'Show in Finder' })).toBeNull();

  // Openable text link shows Open Link directly left of Paste in RecordActions.
  Object.assign(first(), { kind: 'text', text: 'https://example.test/open', files: [] });
  await emit('clipboard_changed', 3);
  const openLinkBtn = await within(pane()).findByRole('button', { name: 'Open Link' });
  expect(openLinkBtn.closest('.history-row-actions')).toBeTruthy();
  const linkActionIds = [...pane().querySelectorAll('.clipboard-detail-toolbar [data-action]')].map((el) => (el as HTMLElement).dataset.action);
  expect(linkActionIds).toEqual(['openTarget', 'paste', 'copy', 'note', 'favorite', 'pin', 'delete']);
  fireEvent.click(openLinkBtn);
  await waitFor(() => expect(calls('clipboard_open_target').at(-1)?.[1]).toEqual({ recordId: 'first', execute: true, fileIndex: undefined }));

  // Openable plain-text absolute path shows Open in RecordActions.
  Object.assign(first(), { kind: 'text', text: '/tmp/plain-path.txt', files: [], openTargetKind: undefined });
  await emit('clipboard_changed', 4);
  const openPathBtn = await within(pane()).findByRole('button', { name: 'Open' });
  expect(openPathBtn.closest('.history-row-actions')).toBeTruthy();
  expect(within(pane()).getByText('/tmp/plain-path.txt')).toBeTruthy();
  const previousCalls = calls('clipboard_open_target').length;
  fireEvent.click(openPathBtn);
  await waitFor(() => expect(calls('clipboard_open_target').slice(previousCalls).map(([, args]) => args))
    .toEqual([{ recordId: 'first', execute: true, fileIndex: undefined }]));
});

it('renders URL link copy buttons while keeping non-link smart cards without copy buttons', async () => {
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_text_copy') return null;
    return baseInvoke(name, args);
  });
  // URL card: only Link appears with Copy Link (no Clean row, Decoded row, or query-parameter table).
  first().text = 'https://example.test/wiki/%E4%B8%AD%E6%96%87?id=42&utm_source=share&q=%E6%B5%8B%E8%AF%95&next=https%3A%2F%2Ftarget.test%2Fgo';
  direct();
  await waitFor(() => expect(pane().querySelector('.clipboard-smart-url .clipboard-detail-text')?.textContent).toBe(first().text));
  expect(pane().querySelector('.clipboard-smart-url [data-meta="clean-url"]')).toBeNull();
  expect(within(pane()).queryByText('Decoded')).toBeNull();
  expect(pane().querySelector('.clipboard-smart-params')).toBeNull();
  expect(pane().querySelector('.clipboard-smart-decoded')).toBeNull();
  expect(within(pane().querySelector<HTMLElement>('.clipboard-detail-content')!).getAllByRole('button', { name: /^Copy\b/ }).map((button) => button.getAttribute('aria-label')))
    .toEqual(['Copy Link']);
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy Link' }));
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: first().text }));

  // DateTime card: ISO UTC -> Local, Unix (s), Unix (ms) copyable; Relative has no copy button
  first().text = '2026-11-25T00:22:55Z';
  await emit('clipboard_changed', 2);
  const epochMs = Date.UTC(2026, 10, 25, 0, 22, 55);
  expect(await within(pane()).findByText(String(epochMs / 1000))).toBeTruthy();
  expect(within(pane()).getByText(String(epochMs))).toBeTruthy();
  expect(within(pane()).getByText('Relative')).toBeTruthy();
  expect(within(pane().querySelector<HTMLElement>('.clipboard-detail-content')!).getAllByRole('button', { name: /^Copy\b/ }).map((button) => button.getAttribute('aria-label')))
    .toEqual(['Copy Local', 'Copy Unix (s)', 'Copy Unix (ms)']);

  // JWT card: status badge and both Payload & Header JSON render together in one view without mode toggles.
  const b64u = (obj: object) => {
    const bytes = new TextEncoder().encode(JSON.stringify(obj));
    let bin = '';
    for (const byte of bytes) bin += String.fromCharCode(byte);
    return btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/g, '');
  };
  first().text = `${b64u({ alg: 'HS256', typ: 'JWT' })}.${b64u({ sub: 'u_1', exp: 1600000000 })}.signature_part`;
  await emit('clipboard_changed', 3);
  expect(await within(pane()).findByText('Expired')).toBeTruthy();
  expect(within(pane()).getByText('HS256')).toBeTruthy();
  expect(pane().querySelector('.clipboard-smart-jwt .clipboard-smart-header')).toBeNull();
  const expRow = pane().querySelector<HTMLElement>('[data-jwt-meta="exp"]')!;
  expect(within(expRow).getByText('Expired')).toBeTruthy();
  const expText = expRow.querySelector('.clipboard-smart-value')?.textContent ?? '';
  expect(expText).toMatch(/^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}$/);
  expect(pane().querySelector('.clipboard-detail-toolbar .clipboard-detail-mode')).toBeNull();
  expect(pane().querySelector('.clipboard-smart-jwt .clipboard-detail-mode')).toBeNull();
  const smartCode = () => pane().querySelector('.clipboard-smart-code')?.textContent;
  const smartCodes = () => [...pane().querySelectorAll('.clipboard-smart-code')].map((el) => el.textContent);
  expect(smartCodes()).toEqual([
    '{\n  "alg": "HS256",\n  "typ": "JWT"\n}',
    '{\n  "sub": "u_1",\n  "exp": 1600000000\n}',
  ]);
  expect([...pane().querySelectorAll<HTMLElement>('[data-jwt-section]')].map((el) => el.dataset.jwtSection)).toEqual(['header', 'payload']);
  expect(within(pane()).getByText('Header')).toBeTruthy();
  expect(within(pane()).getByText('Payload')).toBeTruthy();
  const copyAlgBtn = within(pane()).getByRole('button', { name: 'Copy ALG' });
  const copyExpBtn = within(pane()).getByRole('button', { name: 'Copy EXP' });
  fireEvent.click(copyAlgBtn);
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'HS256' }));
  expect(copyAlgBtn.classList.contains('record-copied')).toBe(true);
  fireEvent.click(copyExpBtn);
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: expText }));
  expect(copyExpBtn.classList.contains('record-copied')).toBe(true);
  const copyHeaderBtn = within(pane()).getByRole('button', { name: 'Copy Header' });
  const copyPayloadBtn = within(pane()).getByRole('button', { name: 'Copy Payload' });
  fireEvent.click(copyHeaderBtn);
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: '{\n  "alg": "HS256",\n  "typ": "JWT"\n}' }));
  expect(copyHeaderBtn.classList.contains('record-copied')).toBe(true);
  fireEvent.click(copyPayloadBtn);
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: '{\n  "sub": "u_1",\n  "exp": 1600000000\n}' }));
  expect(copyPayloadBtn.classList.contains('record-copied')).toBe(true);

  // JWT pending (future nbf without exp) places Not Active badge on the NBF row.
  first().text = `${b64u({ alg: 'HS256', typ: 'JWT' })}.${b64u({ sub: 'u_2', nbf: 4000000000 })}.signature_part`;
  await emit('clipboard_changed', 30);
  expect(await within(pane()).findByText('Not Active')).toBeTruthy();
  expect(pane().querySelector('[data-jwt-meta="exp"]')).toBeNull();
  expect(within(pane().querySelector<HTMLElement>('[data-jwt-meta="nbf"]')!).getByText('Not Active')).toBeTruthy();

  // Base64 and Unicode escape payloads stay plain text without Decoded tabs.
  first().text = 'eyJ1c2VyIjoibmFtaSIsInJvbGUiOiJhZG1pbiJ9';
  await emit('clipboard_changed', 4);
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('eyJ1c2VyIjoibmFtaSIsInJvbGUiOiJhZG1pbiJ9'));
  expect(within(pane()).queryByRole('tab', { name: 'Base64' })).toBeNull();

  first().text = '\\u4f60\\u597d\\u4e16\\u754c';
  await emit('clipboard_changed', 5);
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('\\u4f60\\u597d\\u4e16\\u754c'));
  expect(within(pane()).queryByRole('tab', { name: 'Unescaped' })).toBeNull();
});

it('shows unified two-row file+path cards for regular files, single images, and multiple files', async () => {
  const original = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_open_target') return 'file';
    if (name === 'clipboard_image_qr_codes') return [];
    if (name === 'clipboard_image') return 'data:image/png;base64,iVBORw0KGgo=';
    if (name === 'clipboard_text_copy') return null;
    return original(name, args);
  });

  // Single regular file: unified file+path card with reveal on the file row and copy on the path row.
  const record = first();
  record.kind = 'files';
  record.text = JSON.stringify(['/Users/apple/Downloads/report.pdf']);
  record.files = [{ path: '/Users/apple/Downloads/report.pdf', name: 'report.pdf', exists: true, isDir: false, isImage: false, iconDataUrl: 'data:image/png;base64,aWNvbg==' }];
  direct();
  const revealReport = await within(pane()).findByRole('button', { name: 'Open: report.pdf' });
  expect(within(pane()).getByRole('button', { name: 'Open' }).closest('.history-row-actions')).toBeTruthy();
  expect(within(pane()).queryByRole('button', { name: 'Show in Finder' })).toBeNull();
  expect(pane().querySelector('.clipboard-files')).toBeNull();
  const singleBlocks = pane().querySelectorAll('.clipboard-smart-file-item');
  expect(singleBlocks).toHaveLength(1);
  expect(singleBlocks[0].querySelector('.clipboard-file > img')?.getAttribute('src')).toBe('data:image/png;base64,aWNvbg==');
  const singlePathRow = singleBlocks[0].querySelector<HTMLElement>('.clipboard-smart-file-path')!;
  const singlePathIcon = singlePathRow.querySelector('svg[data-icon="file-path"]');
  expect(singlePathIcon).not.toBeNull();
  expect(singlePathIcon?.querySelectorAll('path')).toHaveLength(2);
  expect(singlePathIcon?.querySelector('rect, mask')).toBeNull();
  expect(singleBlocks[0].contains(revealReport)).toBe(true);
  expect(within(singlePathRow).getByText('/Users/apple/Downloads/report.pdf')).toBeTruthy();
  const copyReport = within(singlePathRow).getByRole('button', { name: 'Copy path: report.pdf' });
  fireEvent.click(copyReport);
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: '/Users/apple/Downloads/report.pdf' }));
  expect(copyReport.classList.contains('record-copied')).toBe(true);
  fireEvent.click(revealReport);
  await waitFor(() => expect(calls('clipboard_open_target').at(-1)?.[1]).toEqual({ recordId: 'first', execute: true, fileIndex: 0 }));

  // Local single image keeps the preview and uses the same unified two-row file+path card (name + reveal on head, path + copy on path row).
  record.kind = 'image';
  record.text = '';
  record.files = [{ path: '/Users/apple/Pictures/photo.png', name: 'photo.png', exists: true, isDir: false, isImage: true, iconDataUrl: 'data:image/png;base64,aWNvbg==' }];
  await emit('clipboard_changed', 2);
  const revealImgBtn = await within(pane()).findByRole('button', { name: 'Open: photo.png' });
  expect(pane().querySelector('.clipboard-image-preview img')).toBeTruthy();
  expect(within(pane()).queryByText('Path')).toBeNull();
  const imageFileCard = pane().querySelector<HTMLElement>('.clipboard-smart-file-item')!;
  expect(imageFileCard.querySelector('.clipboard-file > img')?.getAttribute('src')).toBe('data:image/png;base64,aWNvbg==');
  expect(within(imageFileCard).getByText('photo.png')).toBeTruthy();
  expect(imageFileCard.querySelector('.clipboard-smart-file-head')?.contains(revealImgBtn)).toBe(true);
  const imagePathRow = imageFileCard.querySelector<HTMLElement>('.clipboard-smart-file-path')!;
  expect(imagePathRow.querySelector('svg[data-icon="file-path"]')).not.toBeNull();
  expect(within(imagePathRow).getByText('/Users/apple/Pictures/photo.png')).toBeTruthy();
  expect(within(pane()).getByRole('button', { name: 'Open' }).closest('.history-row-actions')).toBeTruthy();
  expect(within(pane()).queryByRole('button', { name: 'Show in Finder' })).toBeNull();
  const copyImgPathBtn = within(imagePathRow).getByRole('button', { name: 'Copy path: photo.png' });
  fireEvent.click(copyImgPathBtn);
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: '/Users/apple/Pictures/photo.png' }));
  const beforeImageReveal = calls('clipboard_open_target').length;
  fireEvent.click(revealImgBtn);
  await waitFor(() => expect(calls('clipboard_open_target').at(-1)?.[1]).toEqual({ recordId: 'first', execute: true, fileIndex: 0 }));
  expect(calls('clipboard_open_target')).toHaveLength(beforeImageReveal + 1);

  // Missing local image paths keep the full dimmed path selectable and copyable while disabling open; stored pixels remain visible.
  record.files = [{ path: '/Users/apple/Pictures/photo.png', name: 'photo.png', exists: false, isDir: false, isImage: true, iconDataUrl: null }];
  await emit('clipboard_changed', 3);
  const missingImgBtn = await within(pane()).findByRole('button', { name: 'Open: photo.png' });
  const missingCopyBtn = within(pane()).getByRole('button', { name: 'Copy path: photo.png' });
  expect((missingImgBtn as HTMLButtonElement).disabled).toBe(true);
  expect((missingCopyBtn as HTMLButtonElement).disabled).toBe(false);
  const missingImgPath = within(pane()).getByText('/Users/apple/Pictures/photo.png');
  expect(missingImgPath.classList.contains('clipboard-smart-value-missing')).toBe(true);
  expect(pane().querySelector('.clipboard-image-preview img')).not.toBeNull();
  const beforeMissingCopy = calls('clipboard_text_copy').length;
  fireEvent.click(missingCopyBtn);
  await waitFor(() => expect(calls('clipboard_text_copy')).toHaveLength(beforeMissingCopy + 1));
  expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: '/Users/apple/Pictures/photo.png' });
  const beforeMissingReveal = calls('clipboard_open_target').length;
  fireEvent.click(missingImgBtn);
  expect(calls('clipboard_open_target')).toHaveLength(beforeMissingReveal);

  // Pure pixel screenshot (kind === 'image' with empty files): no file card, no Show in Finder.
  record.files = [];
  await emit('clipboard_changed', 4);
  await waitFor(() => expect(pane().querySelector('.clipboard-smart-files')).toBeNull());
  expect(within(pane()).queryByRole('button', { name: 'Show in Finder' })).toBeNull();
  expectNoCopyButtons();

  // Multiple files: existing files enable open and copy; missing files keep full dimmed paths and copy enabled while disabling open.
  record.kind = 'files';
  record.text = JSON.stringify(['/Users/apple/Desktop/a.txt', '/Users/apple/Desktop/b.txt', '/Users/apple/Desktop/trashed-dir']);
  record.files = [
    { path: '/Users/apple/Desktop/a.txt', name: 'a.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null },
    { path: '/Users/apple/Desktop/b.txt', name: 'b.txt', exists: false, isDir: false, isImage: false, iconDataUrl: null },
    { path: '/Users/apple/Desktop/trashed-dir', name: 'trashed-dir', exists: false, isDir: true, isImage: false, iconDataUrl: null },
  ];
  await emit('clipboard_changed', 5);
  await within(pane()).findByText('/Users/apple/Desktop/a.txt');
  expect(within(pane()).queryByText('Folder')).toBeNull();
  expect(pane().querySelector('.clipboard-files')).toBeNull();
  const blocks = pane().querySelectorAll('.clipboard-smart-file-item');
  expect(blocks).toHaveLength(3);
  const revealA = within(blocks[0] as HTMLElement).getByRole('button', { name: 'Open: a.txt' });
  const copyA = within(blocks[0] as HTMLElement).getByRole('button', { name: 'Copy path: a.txt' });
  expect((revealA as HTMLButtonElement).disabled).toBe(false);
  expect((copyA as HTMLButtonElement).disabled).toBe(false);
  fireEvent.click(copyA);
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: '/Users/apple/Desktop/a.txt' }));
  const beforeMultiReveal = calls('clipboard_open_target').length;
  fireEvent.click(revealA);
  await waitFor(() => expect(calls('clipboard_open_target').at(-1)?.[1]).toEqual({ recordId: 'first', execute: true, fileIndex: 0 }));
  expect(calls('clipboard_open_target')).toHaveLength(beforeMultiReveal + 1);
  const revealB = within(blocks[1] as HTMLElement).getByRole('button', { name: 'Open: b.txt' });
  const copyB = within(blocks[1] as HTMLElement).getByRole('button', { name: 'Copy path: b.txt' });
  expect((revealB as HTMLButtonElement).disabled).toBe(true);
  expect((copyB as HTMLButtonElement).disabled).toBe(false);
  expect(blocks[1].querySelector('.clipboard-file svg.lucide-file')).not.toBeNull();
  const missingBPath = within(blocks[1] as HTMLElement).getByText('/Users/apple/Desktop/b.txt');
  expect(missingBPath.classList.contains('clipboard-smart-value-missing')).toBe(true);
  expect(blocks[1].querySelector('.clipboard-smart-file-path svg[data-icon="file-path"]')).not.toBeNull();
  const beforeMissingBCopy = calls('clipboard_text_copy').length;
  fireEvent.click(copyB);
  await waitFor(() => expect(calls('clipboard_text_copy')).toHaveLength(beforeMissingBCopy + 1));
  expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: '/Users/apple/Desktop/b.txt' });
  // A trashed or deleted folder keeps its folder icon and full dimmed path, allows path copy, and disables open.
  const trashedFileEl = blocks[2].querySelector('.clipboard-file') as HTMLElement;
  expect(trashedFileEl.dataset.missing).toBe('true');
  expect(trashedFileEl.querySelector('svg.lucide-folder')).not.toBeNull();
  expect(trashedFileEl.querySelector('svg.lucide-file')).toBeNull();
  const trashedDirPath = within(blocks[2] as HTMLElement).getByText('/Users/apple/Desktop/trashed-dir');
  expect(trashedDirPath.classList.contains('clipboard-smart-value-missing')).toBe(true);
  const revealTrashedDir = within(blocks[2] as HTMLElement).getByRole('button', { name: 'Open: trashed-dir' });
  const copyTrashedDir = within(blocks[2] as HTMLElement).getByRole('button', { name: 'Copy path: trashed-dir' });
  expect((revealTrashedDir as HTMLButtonElement).disabled).toBe(true);
  expect((copyTrashedDir as HTMLButtonElement).disabled).toBe(false);
  fireEvent.click(revealB);
  fireEvent.click(revealTrashedDir);
  expect(calls('clipboard_open_target')).toHaveLength(beforeMultiReveal + 1);

  // Cross-window file status invalidation refreshes the active detail record without closing the panel.
  record.files = [
    { path: '/Users/apple/Desktop/a.txt', name: 'a.txt', exists: false, isDir: false, isImage: false, iconDataUrl: null },
    { path: '/Users/apple/Desktop/b.txt', name: 'b.txt', exists: false, isDir: false, isImage: false, iconDataUrl: null },
    { path: '/Users/apple/Desktop/trashed-dir', name: 'trashed-dir', exists: false, isDir: true, isImage: false, iconDataUrl: null },
  ];
  await emit('clipboard_file_status_changed', 'first');
  await waitFor(() => {
    const firstBlock = pane().querySelectorAll('.clipboard-smart-file-item')[0] as HTMLElement;
    expect((within(firstBlock).getByRole('button', { name: 'Open: a.txt' }) as HTMLButtonElement).disabled).toBe(true);
    expect(within(firstBlock).getByText('/Users/apple/Desktop/a.txt').classList.contains('clipboard-smart-value-missing')).toBe(true);
  });
});

it('renders inline SVG/data-URI as raw text by default with on-demand toolbar Preview toggle and only 4 text metadata rows, plus Cron and radix/octal cards', async () => {
  const typeMeta = () => pane().querySelector('.clipboard-detail-metadata [data-meta="type"] > span:last-child')?.textContent;
  const sizeRow = () => pane().querySelector('.clipboard-detail-metadata [data-meta="size"]');
  const metaLabels = () => [...pane().querySelectorAll('.clipboard-detail-metadata > div > span:first-child')].map((el) => el.textContent);

  // Inline SVG: bare full raw text by default with zero eager <img>, toggled on demand via top-left Text | Preview tabs.
  const svgSource = '<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10"/></svg>';
  first().text = svgSource;
  const rendered = direct();
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(svgSource));
  expect(pane().querySelector('.clipboard-smart-text-card')).toBeNull();
  expect(pane().querySelector('.clipboard-smart-image-card')).toBeNull();
  expect(within(pane()).queryByRole('img', { name: 'SVG Preview' })).toBeNull();
  expect(pane().querySelector('.clipboard-detail-toolbar [data-action="preview"]')).toBeNull();
  expect(pane().querySelector('.clipboard-detail-toolbar > .clipboard-detail-mode')).not.toBeNull();
  expect(pane().querySelector('.clipboard-detail-content .clipboard-detail-mode')).toBeNull();
  expect(within(pane()).queryByRole('group', { name: 'SVG' })).toBeNull();
  expect(typeMeta()).toBe('Text');
  expect(sizeRow()).toBeNull();
  expect(metaLabels()).toEqual(['Application', 'Type', 'Characters', 'Copied']);

  const svgRawTab = within(pane()).getByRole('tab', { name: 'Raw' });
  const svgPreviewTab = within(pane()).getByRole('tab', { name: 'Preview' });
  expect(svgRawTab.getAttribute('aria-selected')).toBe('true');
  expect(svgRawTab.dataset.tab).toBe('raw');
  expect(svgPreviewTab.getAttribute('aria-selected')).toBe('false');
  fireEvent.click(svgPreviewTab);
  const svgImg = await within(pane()).findByRole('img', { name: 'SVG Preview' }) as HTMLImageElement;
  expect(svgImg.src.startsWith('data:image/svg+xml;charset=utf-8,')).toBe(true);
  expect(pane().querySelector('.clipboard-detail-text')).toBeNull();
  expect(within(pane()).getByRole('tab', { name: 'Preview' }).getAttribute('aria-selected')).toBe('true');
  expect(within(pane()).getByRole('tab', { name: 'Raw' }).getAttribute('aria-selected')).toBe('false');
  fireEvent.error(svgImg);
  expect(await within(pane()).findByText('Unable to preview this image data')).toBeTruthy();

  // Switching records resets on-demand image preview back to raw text.
  const secondSvg = '<svg viewBox="0 0 16 16"><rect width="16" height="16"/></svg>';
  records[2] = { ...records[2], kind: 'text', text: secondSvg };
  rendered.rerender(
    <ClipboardDetail
      snapshot={{ ...bridge.snapshot, window: { ...bridge.snapshot.window, clipboardDetailId: 'second' } }}
      native
      t={translator('en')}
      command={async (name, args) => { await bridge.invoke(name, args); }}
      activity={() => {}}
    />,
  );
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(secondSvg));
  expect(within(pane()).queryByRole('img', { name: 'SVG Preview' })).toBeNull();
  expect(within(pane()).getByRole('tab', { name: 'Raw' }).getAttribute('aria-selected')).toBe('true');
  expect(within(pane()).getByRole('tab', { name: 'Preview' }).getAttribute('aria-selected')).toBe('false');
  rendered.rerender(
    <ClipboardDetail
      snapshot={{ ...bridge.snapshot, window: { ...bridge.snapshot.window, clipboardDetailId: 'first' } }}
      native
      t={translator('en')}
      command={async (name, args) => { await bridge.invoke(name, args); }}
      activity={() => {}}
    />,
  );
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(svgSource));
  expect(pane().querySelector('.clipboard-smart-image-card')).toBeNull();

  // data:image/png;base64,... URI also defaults to bare raw text and toggles preview via Raw | Preview tabs.
  first().text = 'data:image/png;base64,iVBORw0KGgo=';
  await emit('clipboard_changed', 2);
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('data:image/png;base64,iVBORw0KGgo='));
  expect(pane().querySelector('.clipboard-smart-text-card')).toBeNull();
  expect(within(pane()).queryByRole('img', { name: 'PNG Preview' })).toBeNull();
  expect(pane().querySelector('.clipboard-detail-toolbar > .clipboard-detail-mode')).not.toBeNull();
  expect(typeMeta()).toBe('Text');
  expect(sizeRow()).toBeNull();
  expect(metaLabels()).toEqual(['Application', 'Type', 'Characters', 'Copied']);
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Preview' }));
  const pngImg = await within(pane()).findByRole('img', { name: 'PNG Preview' }) as HTMLImageElement;
  expect(pngImg.src).toBe('data:image/png;base64,iVBORw0KGgo=');
  expect(sizeRow()).toBeNull();
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Raw' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('data:image/png;base64,iVBORw0KGgo='));

  // Cron expression: natural description and three future runs.
  first().text = '*/15 9-18 * * 1-5';
  await emit('clipboard_changed', 3);
  expect(await within(pane()).findByText('Every 15 minutes, 09:00–18:59, Mon–Fri')).toBeTruthy();
  const nextRun = within(pane()).getByText('Next 1').closest<HTMLElement>('.clipboard-smart-row')!;
  expect(within(nextRun).getByText(/^\d{4}-\d{2}-\d{2} \d{2}:\d{2}$/)).toBeTruthy();
  expect(within(pane()).getByText('Next 2')).toBeTruthy();
  expect(within(pane()).getByText('Next 3')).toBeTruthy();
  expect(within(pane()).getByRole('button', { name: 'Copy Schedule' })).toBeTruthy();
  expect(within(pane()).getByRole('button', { name: 'Copy Next 1' })).toBeTruthy();

  // Explicit radix & octal permissions: 0xFF and 0o755 with row-level copy buttons; chmod stays plain/terminal without smart card.
  first().text = '0xFF';
  await emit('clipboard_changed', 5);
  expect(await within(pane()).findByText('0b11111111')).toBeTruthy();
  expect(within(pane()).queryByText('Permissions')).toBeNull();
  expect(within(pane()).getByText('255')).toBeTruthy();
  expect(within(pane()).getByRole('button', { name: 'Copy DEC' })).toBeTruthy();
  expect(within(pane()).getByRole('button', { name: 'Copy BIN' })).toBeTruthy();

  first().text = '0o755';
  await emit('clipboard_changed', 6);
  expect(await within(pane()).findByText('rwxr-xr-x')).toBeTruthy();
  expect(within(pane()).getByRole('button', { name: 'Copy Permissions' })).toBeTruthy();

  first().text = 'chmod 755';
  await emit('clipboard_changed', 7);
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('chmod 755'));
  expect(pane().querySelector('.clipboard-smart-number')).toBeNull();
});

it('renders smart structured views and plain text consistently without any Rich/Plain toggle', async () => {
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  let payload: { text: string; hasRichText?: boolean } = {
    text: '{"a":1}',
    hasRichText: true,
  };
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_record_detail') {
      const targetId = (args as { recordId?: string })?.recordId;
      if (targetId === 'second') {
        return {
          ...records[2],
          text: 'Rich paragraph',
          hasRichText: true,
          files: [],
        };
      }
      return { ...first(), ...payload, files: [] };
    }
    return baseInvoke(name, args);
  });

  const rendered = direct();
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('{"a":1}'));
  expect(pane().querySelectorAll('.clipboard-detail-toolbar > .clipboard-detail-mode')).toHaveLength(1);
  expect(within(pane()).getByRole('tab', { name: 'Raw' }).getAttribute('aria-selected')).toBe('true');
  expect(pane().querySelector('.clipboard-detail-rich')).toBeNull();
  expect(pane().querySelector<HTMLElement>('.clipboard-detail-text')?.dataset.contentKind).toBe('json');
  expectNoCopyButtons();
  expect(within(pane().querySelector<HTMLElement>('.clipboard-detail-content')!).queryByRole('button', { name: 'Paste' })).toBeNull();
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="type"] > span:last-child')?.textContent).toBe('Text');

  // Inline SVG defaults to bare raw text with top-left Text | Preview tabs, zero eager <img>, and only the 4 text metadata rows (no Size).
  payload = {
    text: '<svg viewBox="0 0 24 24"><rect width="24" height="24"/></svg>',
    hasRichText: true,
  };
  await emit('clipboard_changed', 2);
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(payload.text));
  expect(pane().querySelectorAll('.clipboard-detail-toolbar > .clipboard-detail-mode')).toHaveLength(1);
  expect(pane().querySelector('.clipboard-detail-content .clipboard-detail-mode')).toBeNull();
  expect(pane().querySelector('.clipboard-detail-rich')).toBeNull();
  expect(pane().querySelector('.clipboard-smart-text-card')).toBeNull();
  expect(within(pane()).queryByRole('img', { name: 'SVG Preview' })).toBeNull();
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="type"] > span:last-child')?.textContent).toBe('Text');
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="size"]')).toBeNull();
  expect([...pane().querySelectorAll('.clipboard-detail-metadata > div > span:first-child')].map((el) => el.textContent))
    .toEqual(['Application', 'Type', 'Characters', 'Copied']);
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Preview' }));
  expect(await within(pane()).findByRole('img', { name: 'SVG Preview' })).toBeTruthy();
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="size"]')).toBeNull();

  // Smart card (timestamp) renders plain text + smart card cleanly.
  payload = {
    text: '1700000000',
    hasRichText: true,
  };
  await emit('clipboard_changed', 3);
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('1700000000'));
  expect(pane().querySelector('.clipboard-detail-rich')).toBeNull();
  expect(pane().querySelector('.clipboard-smart-card')).not.toBeNull();
  expect(pane().querySelector('.clipboard-detail-mode')).toBeNull();

  // Ordinary record with stored rich formatting still renders plain text directly without any top-left mode toggle.
  rendered.rerender(
    <ClipboardDetail
      snapshot={{ ...bridge.snapshot, window: { ...bridge.snapshot.window, clipboardDetailId: 'second' } }}
      native
      t={translator('en')}
      command={async (name, args) => { await bridge.invoke(name, args); }}
      activity={vi.fn()}
    />,
  );
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Rich paragraph'));
  expect(pane().querySelector('.clipboard-detail-rich')).toBeNull();
  expect(pane().querySelector('.clipboard-detail-mode')).toBeNull();
});

it('aligns detail key-value rows on a shared grid with left-aligned wrapping values for long labels and results', async () => {
  const longVal = 'https://example.test/very/long/value/'.repeat(6);
  const expectedTarget = `https://target.example.test/page?target=${encodeURIComponent(longVal)}&id=1`;
  const expectedTitle = 'Long Redirected Target Page';
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation((name: string, args?: unknown) => {
    if (name === 'clipboard_link_preview_get') {
      return Promise.resolve({ title: expectedTitle, imageUrl: null, finalUrl: expectedTarget });
    }
    return baseInvoke(name, args);
  });
  first().text = 'https://short.example.test/go/123';
  direct();

  await within(pane()).findByText('Target');
  const urlGrid = pane().querySelector('.clipboard-smart-url > .clipboard-smart-rows')!;
  expect(urlGrid).toBeTruthy();
  expect(urlGrid.querySelectorAll('.clipboard-smart-divider')).toHaveLength(1);
  expect(urlGrid.querySelector('.clipboard-smart-params')).toBeNull();

  const keyNodes = [...urlGrid.querySelectorAll<HTMLElement>('.clipboard-smart-key')];
  expect(keyNodes.map((node) => node.textContent)).toEqual(['Link', 'Target', 'Title']);
  expect(keyNodes.every((node) => node.getAttribute('title') === null)).toBe(true);

  const valueNodes = [...urlGrid.querySelectorAll<HTMLElement>('.clipboard-smart-value')];
  expect(valueNodes.map((node) => node.textContent)).toEqual([first().text, expectedTarget, expectedTitle]);
  expect(valueNodes.every((node) => node.getAttribute('title') === null)).toBe(true);

  // Footer metadata retains label/value structure without native title tooltips anywhere in the detail pane.
  expect(pane().querySelector('.clipboard-detail-metadata > div > span:first-child')?.textContent).toBe('Application');
  expect(pane().querySelectorAll('[title]')).toHaveLength(0);

  // Cron schedule and next runs also share one grid container across the divider without native tooltips.
  first().text = '*/15 9-18 * * 1-5';
  await emit('clipboard_changed', 2);
  await within(pane()).findByText('Next 1');
  const cronGrid = pane().querySelector('.clipboard-smart-cron > .clipboard-smart-rows')!;
  expect(cronGrid.querySelector('.clipboard-smart-section.clipboard-smart-divider')).toBeTruthy();
  expect(cronGrid.querySelectorAll('.clipboard-smart-row')).toHaveLength(4);
  expect(cronGrid.querySelector('.clipboard-smart-key')?.textContent).toBe('Schedule');
  expect(pane().querySelectorAll('[title]')).toHaveLength(0);
});

it('keeps non-tracking parameterized and percent-encoded URLs compact without query tables or decoded cards', async () => {
  const query = Array.from({ length: 26 }, (_, index) => `p${index + 1}=${index + 1}`).join('&');
  const manyParamsUrl = `https://api.example.com/search?${query}`;
  first().text = manyParamsUrl;
  direct();

  await waitFor(() => expect(pane().querySelector('.clipboard-smart-url-source .clipboard-detail-text')?.textContent).toBe(manyParamsUrl));
  expect([...pane().querySelectorAll('.clipboard-smart-url .clipboard-smart-key')].map((el) => el.textContent)).toEqual(['Link']);
  expect(pane().querySelector('.clipboard-smart-url .clipboard-smart-divider')).toBeNull();
  expect(pane().querySelector('.clipboard-smart-params')).toBeNull();
  expect(pane().querySelector('.clipboard-smart-decoded')).toBeNull();

  const percentUrl = 'https://zh.wikipedia.org/wiki/%E4%B8%AD%E6%96%87?q=%E6%B5%8B%E8%AF%95';
  first().text = percentUrl;
  await emit('clipboard_changed', 2);
  await waitFor(() => expect(pane().querySelector('.clipboard-smart-url-source .clipboard-detail-text')?.textContent).toBe(percentUrl));
  expect([...pane().querySelectorAll('.clipboard-smart-url .clipboard-smart-key')].map((el) => el.textContent)).toEqual(['Link']);
  expect(pane().querySelector('.clipboard-smart-url .clipboard-smart-divider')).toBeNull();
  expect(pane().querySelector('.clipboard-smart-decoded')).toBeNull();
});

it('extracts an offscreen image palette below single images and copies clicked swatches', async () => {
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_image_qr_codes') return ['https://example.test/img-qr'];
    if (name === 'clipboard_text_copy') return null;
    return baseInvoke(name, args);
  });

  let sampledCanvasSize: [number, number] | null = null;
  const getContext = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(function (this: HTMLCanvasElement) {
    sampledCanvasSize = [this.width, this.height];
    const pixelCount = this.width * this.height;
    const data = new Uint8ClampedArray(pixelCount * 4);
    const palette: Array<[number, number, number]> = [
      [30, 41, 59],
      [56, 189, 248],
      [129, 140, 248],
      [244, 114, 182],
      [250, 204, 21],
    ];
    for (let i = 0; i < pixelCount; i += 1) {
      const color = palette[i % palette.length];
      data[i * 4] = color[0];
      data[i * 4 + 1] = color[1];
      data[i * 4 + 2] = color[2];
      data[i * 4 + 3] = 255;
    }
    return {
      drawImage: vi.fn(),
      getImageData: vi.fn(() => ({ data })),
    } as unknown as CanvasRenderingContext2D;
  });

  try {
    Object.assign(first(), {
      kind: 'image',
      text: '',
      width: 1920,
      height: 1080,
      size: 204800,
      characterCount: null,
      files: [{ path: '/Users/apple/Desktop/shot.png', name: 'shot.png', exists: true, isDir: false, isImage: true, iconDataUrl: null }],
    });
    direct();

    const img = await waitFor(() => {
      const node = pane().querySelector<HTMLImageElement>('.clipboard-image-preview img');
      expect(node).toBeTruthy();
      return node!;
    });
    expect(img.getAttribute('src')).toMatch(/^nami-media:\/\/localhost\/image\/first\?w=\d+&scope=detail$/);
    expect(img.getAttribute('crossorigin')).toBe('anonymous');
    expect(calls('clipboard_image')).toHaveLength(0);
    Object.defineProperties(img, {
      naturalWidth: { value: 1920, configurable: true },
      naturalHeight: { value: 1080, configurable: true },
    });
    fireEvent.load(img);

    const paletteGroup = await within(pane()).findByRole('group', { name: 'Color Palette' });
    expect(sampledCanvasSize).toEqual([48, 27]);
    const swatches = within(paletteGroup).getAllByRole('button');
    expect(swatches.map((button) => button.querySelector('.clipboard-palette-hex')?.textContent).sort()).toEqual(['#1E293B', '#38BDF8', '#818CF8', '#F472B6', '#FACC15']);
    const skyButton = within(paletteGroup).getByRole('button', { name: 'Copy #38BDF8' });
    const slateButton = within(paletteGroup).getByRole('button', { name: 'Copy #1E293B' });
    const skyChip = skyButton.querySelector<HTMLElement>('.clipboard-palette-chip')!;
    const slateChip = slateButton.querySelector<HTMLElement>('.clipboard-palette-chip')!;
    expect(skyChip.style.getPropertyValue('--swatch-check')).toBe('#141518');
    expect(slateChip.style.getPropertyValue('--swatch-check')).toBe('#FFFFFF');
    expect(skyChip.dataset.swatchTone).toBeUndefined();
    expect(slateChip.dataset.swatchTone).toBe('dark');
    fireEvent.click(skyButton);
    await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: '#38BDF8' }));
    expect(skyButton.classList.contains('record-copied')).toBe(true);
    expect(skyButton.querySelector('svg.clipboard-palette-check.copy-success')).toBeTruthy();

    // Ordering under single image: ImagePreview -> Color Palette -> QR -> Compact Path card
    await within(pane()).findByText('https://example.test/img-qr');
    const qrCard = pane().querySelector('.clipboard-smart-qr-list')!;
    const pathCard = pane().querySelector('.clipboard-smart-files')!;
    expect(img.compareDocumentPosition(paletteGroup) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(paletteGroup.compareDocumentPosition(qrCard) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(qrCard.compareDocumentPosition(pathCard) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    // Switching back to a text record clears the extracted image palette.
    Object.assign(first(), { kind: 'text', text: 'Plain text record', files: [] });
    await emit('clipboard_changed', 2);
    await waitFor(() => expect(pane().querySelector('.clipboard-smart-palette')).toBeNull());
  } finally {
    getContext.mockRestore();
  }
});

it('keeps the list selection and keyboard target on the current record when detail copy inserts a new top record', async () => {
  records[1] = {
    ...first(),
    kind: 'files',
    text: JSON.stringify(['/Users/apple/.agents/skills/ui-ux-review']),
    characterCount: null,
    size: null,
    files: [{ path: '/Users/apple/.agents/skills/ui-ux-review', name: 'ui-ux-review', exists: true, isDir: true, isImage: false, iconDataUrl: null }],
  };
  let revision = 10;
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_files') return structuredClone(records.find((record) => record.id === (args as { recordId: string }).recordId)?.files ?? []);
    if (name === 'clipboard_text_copy') {
      const text = (args as { text: string }).text;
      const inserted: ClipboardDetailData = {
        id: `copied-${++revision}`,
        kind: 'text',
        title: '',
        text,
        date: '2026-11-27T09:10:00Z',
        isFavorite: false,
        isPinned: false,
        sourceApp: { name: 'Nami', iconDataUrl: null },
        width: null,
        height: null,
        size: null,
        characterCount: text.length,
        files: [],
      };
      records = [records[0], inserted, ...records.slice(1)];
      bridge.listeners.get('clipboard_changed')?.forEach((callback) => callback({ payload: revision }));
      return null;
    }
    return baseInvoke(name, args);
  });

  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
  await screen.findByRole('region', { name: 'Clipboard preview' });
  const copyPath = await within(pane()).findByRole('button', { name: 'Copy path: ui-ux-review' });

  fireEvent.click(copyPath);
  await waitFor(() => expect(row('copied-11')).toBeTruthy());

  // The new text record appears at the top of the unpinned list, while focus/selection and details stay on "first".
  expect(bridge.snapshot.window.clipboardDetailId).toBe('first');
  expect(row('first').classList.contains('selected')).toBe(true);
  expect(row('first').dataset.keyboardCurrent).toBe('true');
  expect(row('first').querySelector('button')?.getAttribute('aria-pressed')).toBe('true');
  expect(row('first').querySelector('button')?.getAttribute('aria-current')).toBe('true');
  expect(row('copied-11').classList.contains('selected')).toBe(false);
  expect(row('copied-11').dataset.keyboardCurrent).toBeUndefined();
  expect(within(pane()).getByText('/Users/apple/.agents/skills/ui-ux-review')).toBeTruthy();
  expect(copyPath.classList.contains('record-copied')).toBe(true);
});

it('shows hover tooltip bubbles without native title conflicts for every button in clipboard details', async () => {
  records[1] = {
    ...records[1],
    kind: 'text',
    text: '{"hello":"world"}',
  };
  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
  await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('{"hello":"world"}'));

  // Detail toolbar icon buttons omit hover tooltips and native titles while keeping aria-labels.
  const detail = pane();
  const toolbarIconButtons = Array.from(detail.querySelectorAll<HTMLButtonElement>('.history-row-actions button:not(:disabled)'));
  expect(toolbarIconButtons.length).toBeGreaterThanOrEqual(4);
  for (const button of toolbarIconButtons) {
    expect(button.hasAttribute('data-tooltip')).toBe(false);
    expect(button.getAttribute('title')).toBeNull();
    fireEvent.mouseOver(button);
    expect(screen.queryByRole('tooltip')).toBeNull();
  }

  expect(within(detail).queryByRole('button', { name: 'Rich' })).toBeNull();
  expect(within(detail).queryByRole('button', { name: 'Format' })).toBeNull();
  expect(within(detail).queryByRole('button', { name: 'Original' })).toBeNull();
  expect(within(detail).queryByRole('button', { name: 'Translate' })).toBeNull();

  // Plain text exposes Translate without hover tooltip or native title.
  records[1] = { ...records[1], kind: 'text', text: 'Hello plain detail' };
  await emit('clipboard_changed', 99);
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('Hello plain detail'));
  const translateButton = within(detail).getByRole('button', { name: 'Translate' });
  expect(translateButton.hasAttribute('data-tooltip')).toBe(false);
  expect(translateButton.getAttribute('title')).toBeNull();
  fireEvent.mouseOver(translateButton);
  expect(screen.queryByRole('tooltip')).toBeNull();

  // Valid JSON switches via top segmented Raw | Pretty | Minified tabs without Decoded tabs.
  records[1] = { ...records[1], kind: 'text', text: '{"hello":"world"}' };
  await emit('clipboard_changed', 100);
  await waitFor(() => expect(within(detail).getByRole('tab', { name: 'Pretty' })).toBeTruthy());
  expect(within(detail).queryByRole('tab', { name: 'Base64' })).toBeNull();
  fireEvent.click(within(detail).getByRole('tab', { name: 'Pretty' }));
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('{\n  "hello": "world"\n}'));

  // Switch to a single-image record with palette, QR link, and compact path actions.
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_image_qr_codes') return ['https://example.com/qr'];
    return baseInvoke(name, args);
  });
  records[1] = {
    ...records[1],
    kind: 'image',
    text: '',
    files: [{ path: '/tmp/wallpaper.jpg', name: 'wallpaper.jpg', exists: true, isDir: false, isImage: true, iconDataUrl: null }],
    imageIndexStatus: 'unindexed',
  };
  await emit('clipboard_changed', { revision: 101, id: 'first' });
  await windowState({ clipboardDetailId: 'second' });
  await windowState({ clipboardDetailId: 'first' });
  await waitFor(() => expect(within(pane()).getByRole('button', { name: 'Copy path: wallpaper.jpg' })).toBeTruthy());

  const img = await waitFor(() => {
    const node = pane().querySelector<HTMLImageElement>('.clipboard-image-preview img');
    expect(node).toBeTruthy();
    return node!;
  });
  Object.defineProperty(img, 'naturalWidth', { value: 4, configurable: true });
  Object.defineProperty(img, 'naturalHeight', { value: 4, configurable: true });
  const ctxSpy = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
    drawImage: vi.fn(),
    getImageData: () => ({
      data: new Uint8ClampedArray(16 * 4).map((_, i) => [0x20, 0x3d, 0x63, 255][i % 4]),
    }),
  } as unknown as CanvasRenderingContext2D);
  try {
    fireEvent.load(img);
    const swatch = await within(pane()).findByRole('button', { name: 'Copy #203D63' });
    fireEvent.mouseOver(swatch);
    expect(screen.queryByRole('tooltip')).toBeNull();

    const revealButton = within(pane()).getByRole('button', { name: 'Open: wallpaper.jpg' });
    fireEvent.mouseOut(swatch, { relatedTarget: revealButton });
    expect(screen.queryByRole('tooltip')).toBeNull();

    // Image view omits Translate; Note and Delete keep localized aria-labels without hover bubbles.
    expect(within(pane()).queryByRole('button', { name: 'Translate' })).toBeNull();
    const deleteButton = within(pane()).getByRole('button', { name: 'Delete' });
    fireEvent.mouseOver(deleteButton);
    expect(screen.queryByRole('tooltip')).toBeNull();
    await emit('locale_changed', 'zh-CN');
    const zhPane = () => screen.getByRole('region', { name: '剪贴板预览' });
    await waitFor(() => expect(within(zhPane()).getByRole('button', { name: '删除' }).hasAttribute('data-tooltip')).toBe(false));
    expect(within(zhPane()).getByRole('button', { name: '备注' }).hasAttribute('data-tooltip')).toBe(false);
    await emit('locale_changed', 'en');
    await waitFor(() => expect(within(pane()).getByRole('button', { name: 'Delete' }).hasAttribute('data-tooltip')).toBe(false));

    await waitFor(() => expect(within(pane()).getByRole('button', { name: 'Open Link' })).toBeTruthy(), { timeout: 1000 });
    const allImageButtons = Array.from(pane().querySelectorAll<HTMLButtonElement>('button:not(:disabled)'));
    for (const button of allImageButtons) {
      expect(button.hasAttribute('data-tooltip')).toBe(false);
      expect(button.getAttribute('title')).toBeNull();
    }
    expect(within(pane()).getByRole('button', { name: 'Copy path: wallpaper.jpg' }).hasAttribute('data-tooltip')).toBe(false);
  } finally {
    ctxSpy.mockRestore();
  }
});

it('plays transparent green completion animation on translate, favorite, open link, reveal file, and ocr actions', async () => {
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_open_target') {
      const { execute } = args as { execute: boolean };
      return execute ? null : 'link';
    }
    if (name === 'clipboard_image_qr_codes') return ['https://example.com/qr'];
    return baseInvoke(name, args);
  });

  records[1] = {
    ...records[1],
    kind: 'text',
    text: 'https://example.com/hello',
    isFavorite: false,
    isPinned: false,
  };
  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
  await screen.findByRole('region', { name: 'Clipboard preview' });

  // Open target (toolbar link) shows green checkmark completion state.
  const openTargetBtn = await within(pane()).findByRole('button', { name: 'Open Link' });
  fireEvent.click(openTargetBtn);
  await waitFor(() => expect(openTargetBtn.classList.contains('record-copied')).toBe(true));
  expect(openTargetBtn.querySelector('.copy-success')).toBeTruthy();

  // Favorite shows green checkmark completion state when marking favorite.
  const favBtn = within(pane()).getByRole('button', { name: 'Tag' });
  fireEvent.click(favBtn);
  await waitFor(() => expect(favBtn.classList.contains('record-copied')).toBe(true));
  expect(favBtn.querySelector('.copy-success')).toBeTruthy();

  // Link records omit Translate in Detail.
  expect(within(pane()).queryByRole('button', { name: 'Translate' })).toBeNull();

  // Translate in Detail triggers directly without green checkmark transition on ordinary text.
  records[1] = {
    ...records[1],
    kind: 'text',
    text: 'Hello clipboard',
  };
  await emit('clipboard_changed', { revision: 102, id: 'first' });
  await windowState({ clipboardDetailId: 'second' });
  await windowState({ clipboardDetailId: 'first' });
  const translateBtn = await within(pane()).findByRole('button', { name: 'Translate' });
  fireEvent.click(translateBtn);
  await waitFor(() => expect(calls('clipboard_record_process').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'translate' }));
  expect(translateBtn.classList.contains('record-copied')).toBe(false);
  expect(translateBtn.querySelector('.copy-success')).toBeNull();

  // Single-image detail: Reveal file & QR Open Link both show green checkmark completion states.
  records[1] = {
    ...records[1],
    kind: 'image',
    text: '',
    files: [{ path: '/tmp/shot.png', name: 'shot.png', exists: true, isDir: false, isImage: true, iconDataUrl: null }],
  };
  await emit('clipboard_changed', { revision: 103, id: 'first' });
  await windowState({ clipboardDetailId: 'second' });
  await windowState({ clipboardDetailId: 'first' });

  const revealBtn = await within(pane()).findByRole('button', { name: 'Open: shot.png' });
  fireEvent.click(revealBtn);
  await waitFor(() => expect(revealBtn.classList.contains('record-copied')).toBe(true));
  expect(revealBtn.querySelector('.copy-success')).toBeTruthy();

  const qrOpenBtn = await within(pane()).findByRole('button', { name: 'Open Link' }, { timeout: 1000 });
  fireEvent.click(qrOpenBtn);
  await waitFor(() => expect(qrOpenBtn.classList.contains('record-copied')).toBe(true));
  expect(qrOpenBtn.querySelector('.copy-success')).toBeTruthy();
});

it('leaves the detail pane blank without placeholder copy when no record is selected', () => {
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = null;
  render(<ClipboardDetail snapshot={bridge.snapshot} native t={translator('en')} command={vi.fn()} activity={vi.fn()} />);
  expect(within(pane()).queryByText('No record selected')).toBeNull();
  expect(pane().querySelector('.history-empty')).toBeNull();
});

it('switches image detail between Image and Text tabs with Copy/Paste actions, resets on record switch, and lets Escape dismiss directly', async () => {
  records[1] = {
    ...first(),
    kind: 'image',
    text: '',
    width: 640,
    height: 480,
    size: 4096,
    characterCount: null,
    imageIndexStatus: 'indexed',
    ocrText: 'Recognized line 1\nRecognized line 2',
  };
  let pasteOutcome: { status: 'dispatched' | 'failed'; copyStatus: 'not_written' | 'current' | 'superseded'; code: string | null } = { status: 'dispatched', copyStatus: 'current', code: null };
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_text_copy') return null;
    if (name === 'clipboard_text_paste') return pasteOutcome;
    return baseInvoke(name, args);
  });
  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-image-preview')).not.toBeNull());
  expect(within(pane()).queryByRole('button', { name: 'Extract text' })).toBeNull();
  expect(within(row('first')).queryByRole('button', { name: 'Extract text' })).toBeNull();
  expect(within(row('first')).queryByRole('button', { name: 'Translate' })).toBeNull();
  expect(within(pane()).queryByRole('button', { name: 'Translate' })).toBeNull();
  const modeGroup = within(pane()).getByRole('tablist', { name: 'Image view' });
  const modeButtons = within(modeGroup).getAllByRole('tab');
  expect(modeButtons.map((btn) => btn.textContent)).toEqual(['Image', 'Text']);
  const [imageTab, textTab] = modeButtons;
  expect(imageTab.getAttribute('aria-selected')).toBe('true');
  expect(textTab.getAttribute('aria-selected')).toBe('false');
  expect(imageTab.tabIndex).toBe(0);
  expect(textTab.tabIndex).toBe(-1);
  expect(imageTab.dataset.tooltip).toBeUndefined();
  expect(textTab.dataset.tooltip).toBeUndefined();
  expect(within(pane()).getByRole('button', { name: 'Copy' })).toBeTruthy();
  expect(within(pane()).getByRole('button', { name: 'Paste' })).toBeTruthy();
  expect(within(pane()).queryByText('Dimensions')).toBeNull();
  expect(within(pane()).getByText('Size')).toBeTruthy();
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="size"] > span:last-child')?.textContent).toContain('640 × 480 ·');
  expect(within(pane()).queryByText('Characters')).toBeNull();

  // Switch to Text tab: renders OCR text, adds Translate before pinned Paste + Copy (no Back button), switches metadata to Characters.
  fireEvent.click(textTab);
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Recognized line 1\nRecognized line 2'));
  expect(pane().querySelector('.clipboard-image-preview')).toBeNull();
  expect(imageTab.getAttribute('aria-selected')).toBe('false');
  expect(textTab.getAttribute('aria-selected')).toBe('true');
  expect(imageTab.tabIndex).toBe(-1);
  expect(textTab.tabIndex).toBe(0);
  expect(within(pane()).queryByRole('button', { name: 'Back' })).toBeNull();
  const actions = [...pane().querySelectorAll('[data-action]')].map((el) => (el as HTMLElement).dataset.action);
  expect(actions).toEqual(['translate', 'paste', 'copy', 'note', 'favorite', 'pin', 'delete']);
  expect(within(pane()).queryByText('Dimensions')).toBeNull();
  expect(within(pane()).queryByText('640 × 480')).toBeNull();
  expect(within(pane()).queryByText('Size')).toBeNull();
  expect(within(pane()).getByText('Characters')).toBeTruthy();
  expect(pane().querySelector('.clipboard-detail-metadata')?.textContent).toContain('35');
  expect(calls('clipboard_record_process')).toHaveLength(0);

  // Cmd+T remains a silent no-op for image records even on the Text tab; only the toolbar Translate button starts translation.
  fireEvent.keyDown(pane(), { key: 't', code: 'KeyT', metaKey: true });
  await emit('clipboard_translate_requested', null);
  expect(calls('clipboard_record_process')).toHaveLength(0);

  // Click Copy in toolbar: copies text with sourceRecordId, shows green checkmark, keeps Text tab active.
  const copyBtn = within(pane()).getByRole('button', { name: 'Copy' });
  fireEvent.click(copyBtn);
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'Recognized line 1\nRecognized line 2', sourceRecordId: 'first' }));
  await waitFor(() => expect(copyBtn.classList.contains('record-copied')).toBe(true));
  expect(copyBtn.querySelector('.copy-success')).toBeTruthy();
  expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Recognized line 1\nRecognized line 2');

  // Click Paste in toolbar: silent on failed auto-paste, green checkmark on dispatched auto-paste.
  const pasteBtn = within(pane()).getByRole('button', { name: 'Paste' });
  pasteOutcome = { status: 'failed', copyStatus: 'not_written', code: 'target_unavailable' };
  fireEvent.click(pasteBtn);
  await waitFor(() => expect(calls('clipboard_text_paste')).toHaveLength(1));
  expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Recognized line 1\nRecognized line 2', sourceRecordId: 'first' });
  expect(pasteBtn.classList.contains('record-copied')).toBe(false);
  expect(pane().querySelector('.record-feedback')).toBeNull();

  pasteOutcome = { status: 'dispatched', copyStatus: 'current', code: null };
  fireEvent.click(pasteBtn);
  await waitFor(() => expect(calls('clipboard_text_paste')).toHaveLength(2));
  await waitFor(() => expect(pasteBtn.classList.contains('record-copied')).toBe(true));
  expect(pasteBtn.querySelector('.copy-success')).toBeTruthy();

  // Escape in Text tab hides clipboard directly (does not consume Escape as a detail sub-mode).
  const hidesBefore = calls('window_hide').length;
  fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
  await waitFor(() => expect(calls('window_hide')).toHaveLength(hidesBefore + 1));
  expect(calls('clipboard_detail_mode_exit')).toHaveLength(0);
  expect(calls('window_hide').at(-1)?.[1]).toEqual({ region: 'clipboard' });

  // Switch back to Image tab: restores preview and combined image Size metadata, keeping pinned Paste/Copy.
  fireEvent.click(imageTab);
  await waitFor(() => expect(pane().querySelector('.clipboard-image-preview')).not.toBeNull());
  expect(within(pane()).queryByText('Dimensions')).toBeNull();
  expect(within(pane()).getByText('Size')).toBeTruthy();
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="size"] > span:last-child')?.textContent).toContain('640 × 480 ·');
  expect(within(pane()).queryByText('Characters')).toBeNull();
  expect(within(pane()).getByRole('button', { name: 'Copy' })).toBeTruthy();
  expect(within(pane()).getByRole('button', { name: 'Paste' })).toBeTruthy();

  // Switching to another record and returning resets image view back to default Image tab.
  fireEvent.click(textTab);
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Recognized line 1\nRecognized line 2'));
  fireEvent.mouseMove(row('second'), { clientX: 40, clientY: 90 });
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Second text'));
  fireEvent.mouseMove(row('first'), { clientX: 40, clientY: 40 });
  await waitFor(() => expect(pane().querySelector('.clipboard-image-preview')).not.toBeNull());
  expect(within(within(pane()).getByRole('tablist', { name: 'Image view' })).getByRole('tab', { name: 'Image' }).getAttribute('aria-selected')).toBe('true');

  // Localized Chinese labels ("图片" / "文本").
  await emit('locale_changed', 'zh-CN');
  const zhPane = () => screen.getByRole('region', { name: '剪贴板预览' });
  const zhButtons = within(within(zhPane()).getByRole('tablist', { name: '图片视图' })).getAllByRole('tab');
  expect(zhButtons.map((btn) => btn.textContent)).toEqual(['图片', '文本']);
});

it('enlarges detail image records and single image files on click without adding copy/save actions or affecting list rows', async () => {
  bridge.snapshot.capabilities.nativeChrome = true;
  let failEnlarge = false;
  const original = bridge.invoke.getMockImplementation()!;
  let revision = 0;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_image_enlarge') {
      if (failEnlarge) throw new Error('image_enlarge_failed');
      return null;
    }
    return original(name, args);
  });

  // Normal clipboard image record: detail preview enlarges on click, list row stays click-to-paste (no trigger).
  first().kind = 'image';
  first().text = '';
  first().width = 800;
  first().height = 600;
  first().size = 12345;
  const rendered = await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  expect(row('first').querySelector('.clipboard-image-trigger')).toBeNull();

  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-image-preview img')).toBeTruthy());
  const imgTrigger = within(pane()).getByRole('button', { name: 'Enlarge' });
  expect(imgTrigger.hasAttribute('data-tooltip')).toBe(false);
  // Normal image records must NOT gain Copy/Download action buttons.
  expectNoCopyButtons();
  expect(within(pane()).queryByRole('button', { name: 'Download' })).toBeNull();

  fireEvent.click(imgTrigger);
  await waitFor(() => expect(calls('clipboard_image_enlarge').at(-1)?.[1]).toEqual({ recordId: 'first' }));

  // Failed enlargement stays silent without floating record-feedback captions and releases cleanly.
  failEnlarge = true;
  await act(async () => { fireEvent.click(imgTrigger); });
  expect(pane().querySelector('.record-feedback')).toBeNull();
  expect(within(pane()).queryByText('Image action failed. Try again.')).toBeNull();
  failEnlarge = false;

  // Single image file record also supports click-to-enlarge without Copy/Download buttons.
  records[2].kind = 'files';
  records[2].text = JSON.stringify(['/synthetic/photo.png']);
  records[2].files = [{ path: '/synthetic/photo.png', name: 'photo.png', exists: true, isDir: false, isImage: true, iconDataUrl: null }];
  fireEvent.mouseMove(row('second'), { clientX: 40, clientY: 90 });
  await waitFor(() => expect(pane().querySelector('.clipboard-image-preview img')).toBeTruthy());
  expect(within(pane()).queryByRole('button', { name: 'Download' })).toBeNull();
  fireEvent.click(within(pane()).getByRole('button', { name: 'Enlarge' }));
  await waitFor(() => expect(calls('clipboard_image_enlarge').at(-1)?.[1]).toEqual({ recordId: 'second' }));

  // Without nativeChrome capability, detail image preview renders non-clickable image without Enlarge trigger.
  rendered.unmount();
  bridge.snapshot.capabilities.nativeChrome = false;
  direct();
  await waitFor(() => expect(pane().querySelector('.clipboard-image-preview img')).toBeTruthy());
  expect(within(pane()).queryByRole('button', { name: 'Enlarge' })).toBeNull();
});

it('supports click-to-enlarge without Copy or Download actions for SVG and data:image/* previews', async () => {
  bridge.snapshot.capabilities.nativeChrome = true;
  bridge.snapshot.capabilities.clipboardWrite = true;
  const original = bridge.invoke.getMockImplementation()!;
  let revision = 0;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_data_image_enlarge') return null;
    return original(name, args);
  });

  // 1) data:image/png;base64,... defaults to raw text and opens preview/enlarge via Raw | Preview tabs
  const pngPayload = 'iVBORw0KGgo=';
  first().text = `data:image/png;base64,${pngPayload}`;
  direct();
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(`data:image/png;base64,${pngPayload}`));
  expect(within(pane()).queryByRole('img', { name: 'PNG Preview' })).toBeNull();
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Preview' }));
  await within(pane()).findByRole('img', { name: 'PNG Preview' });

  const enlargeBtn = within(pane()).getByRole('button', { name: 'Enlarge' });
  expect(enlargeBtn.hasAttribute('data-tooltip')).toBe(false);
  expectNoCopyButtons();
  expect(within(pane()).queryByRole('button', { name: 'Download' })).toBeNull();

  fireEvent.click(enlargeBtn);
  await waitFor(() => expect(calls('clipboard_data_image_enlarge').at(-1)?.[1]).toEqual({
    imageBase64: pngPayload,
    naturalWidth: null,
    naturalHeight: null,
    vector: false,
  }));
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Raw' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(`data:image/png;base64,${pngPayload}`));

  // 2) Inline SVG preview opens on demand, rasterizes crisply for Enlarge, and hides Enlarge when broken.
  const svgSource = '<svg viewBox="0 0 24 24"><path stroke-width="1.5" d="M2 2h20v20H2z"/></svg>';
  first().text = svgSource;
  await emit('clipboard_changed', 2);
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(svgSource));
  expect(within(pane()).queryByRole('img', { name: 'SVG Preview' })).toBeNull();
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Preview' }));
  const svgImg = await within(pane()).findByRole('img', { name: 'SVG Preview' });
  expectNoCopyButtons();
  expect(within(pane()).queryByRole('button', { name: 'Download' })).toBeNull();

  const drawImage = vi.fn();
  const clearRect = vi.fn();
  const ctxSpy = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({ clearRect, drawImage } as unknown as CanvasRenderingContext2D);
  const dataUrlSpy = vi.spyOn(HTMLCanvasElement.prototype, 'toDataURL').mockReturnValue('data:image/png;base64,U1ZHUkFTVEVS');
  const origImage = globalThis.Image;
  class InstantImage {
    onload: (() => void) | null = null;
    onerror: (() => void) | null = null;
    set src(_value: string) { queueMicrotask(() => this.onload?.()); }
  }
  vi.stubGlobal('Image', InstantImage);
  try {
    fireEvent.click(within(pane()).getByRole('button', { name: 'Enlarge' }));
    await waitFor(() => expect(calls('clipboard_data_image_enlarge').at(-1)?.[1]).toEqual({
      imageBase64: 'U1ZHUkFTVEVS',
      naturalWidth: 24,
      naturalHeight: 24,
      vector: true,
    }));
  } finally {
    ctxSpy.mockRestore();
    dataUrlSpy.mockRestore();
    vi.stubGlobal('Image', origImage);
  }

  // Broken image preview hides Enlarge trigger.
  fireEvent.error(svgImg);
  expect(await within(pane()).findByText('Unable to preview this image data')).toBeTruthy();
  expect(within(pane()).queryByRole('button', { name: 'Enlarge' })).toBeNull();
});

it('sizes vector SVG markup safely and decodes UTF-8 base64 payloads for imageDataExport', () => {
  expect(computeVectorRasterSize(24, 24, 360, 2, 2048)).toEqual({ width: 720, height: 720 });
  expect(computeVectorRasterSize(200, 100, 360, 2, 2048)).toEqual({ width: 1440, height: 720 });
  expect(computeVectorRasterSize(2000, 100, 360, 2, 2048)).toEqual({ width: 2048, height: 102 });

  // Preserves stroke-width while updating root width/height and injecting missing viewBox/xmlns.
  const resized = sizeSvgMarkup('<svg width="24" height="24" stroke-width="2"><circle cx="12" cy="12" r="10"/></svg>', 720, 720, 24, 24);
  expect(resized).toContain('xmlns="http://www.w3.org/2000/svg"');
  expect(resized).toContain('viewBox="0 0 24 24"');
  expect(resized).toContain('width="720"');
  expect(resized).toContain('height="720"');
  expect(resized).toContain('stroke-width="2"');

  expect(decodeUtf8Base64('5L2g5aW9IE5hbWk=')).toBe('你好 Nami');
});

it('keeps clipboard shortcuts working after clicking inside the detail pane while preserving native text copy and dialog isolation', async () => {
  await open();
  const detail = pane();
  const text = detail.querySelector<HTMLElement>('.clipboard-detail-text')!;
  // Clicking a detail toolbar button must not trap DOM focus on the button.
  const favoriteBtn = within(detail).getByRole('button', { name: 'Tag' });
  expect(fireEvent.mouseDown(favoriteBtn)).toBe(false);

  // Clicking empty detail area moves focus into the detail pane.
  act(() => detail.focus());
  expect(document.activeElement).toBe(detail);

  // ⌥⌘P pins the clipboard window from inside the detail pane without moving focus away.
  const pinsBefore = calls('window_pin').length;
  expect(fireEvent.keyDown(detail, { key: 'p', code: 'KeyP', metaKey: true, altKey: true })).toBe(false);
  await waitFor(() => expect(calls('window_pin').length).toBe(pinsBefore + 1));
  expect(calls('window_pin').at(-1)?.[1]).toEqual({ region: 'clipboard', pinned: true });

  // ⌘D bookmarks the current record into the single bookmark group from inside the detail pane.
  const updatesBefore = calls('clipboard_record_update').length;
  expect(fireEvent.keyDown(detail, { key: 'd', code: 'KeyD', metaKey: true })).toBe(false);
  await waitFor(() => expect(calls('clipboard_record_update').length).toBe(updatesBefore + 1));
  expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'bookmark', bookmarkIds: ['bm-1'] });

  // Enter pastes the current record when detail surface (not an explicitly focused button) has focus.
  const usesBefore = calls('clipboard_record_use').length;
  expect(fireEvent.keyDown(detail, { key: 'Enter', code: 'Enter' })).toBe(false);
  await waitFor(() => expect(calls('clipboard_record_use').length).toBe(usesBefore + 1));
  expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'activate' });

  // ⌘1 quick-pastes slot 1 (pinned) and ⌘2 quick-pastes slot 2 (first) from inside the detail pane.
  expect(fireEvent.keyDown(detail, { key: '1', code: 'Digit1', metaKey: true })).toBe(false);
  await waitFor(() => expect(calls('clipboard_record_use').length).toBe(usesBefore + 2));
  expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'pinned', action: 'paste' });
  expect(fireEvent.keyDown(detail, { key: '2', code: 'Digit2', metaKey: true })).toBe(false);
  await waitFor(() => expect(calls('clipboard_record_use').length).toBe(usesBefore + 3));
  expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'paste' });

  // ⌘↵ forwards polymorphic plain-text paste from the detail pane for text, file, and image records.
  expect(fireEvent.keyDown(detail, { key: 'Enter', code: 'Enter', metaKey: true })).toBe(false);
  await waitFor(() => expect(calls('clipboard_record_use').length).toBe(usesBefore + 4));
  expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'pastePlain' });

  // Native ⌘C on selected detail text is never intercepted.
  const selection = document.getSelection()!;
  const range = document.createRange();
  range.selectNodeContents(text);
  selection.removeAllRanges();
  selection.addRange(range);
  try {
    expect(fireEvent.keyDown(text, { key: 'c', code: 'KeyC', metaKey: true })).toBe(true);
  } finally {
    selection.removeAllRanges();
  }

  // ArrowDown navigates to the next record and returns focus to the list.
  expect(fireEvent.keyDown(detail, { key: 'ArrowDown', code: 'ArrowDown' })).toBe(false);
  await waitFor(() => expect(document.activeElement).toBe(row('second').querySelector('.history-row-select')));
  expect(bridge.snapshot.window.clipboardDetailId).toBe('second');

  // Clicking detail again and pressing ⌘F focuses and selects the search input.
  act(() => detail.focus());
  expect(fireEvent.keyDown(detail, { key: 'f', code: 'KeyF', metaKey: true })).toBe(false);
  const search = screen.getByRole('searchbox');
  expect(document.activeElement).toBe(search);

  // Clicking detail again and pressing ⌘K opens the shortcuts popover.
  act(() => detail.focus());
  expect(fireEvent.keyDown(detail, { key: 'k', code: 'KeyK', metaKey: true })).toBe(false);
  expect(await screen.findByRole('dialog', { name: 'Shortcuts' })).toBeTruthy();
  fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });

  // Opening the detail note editor blocks shortcut forwarding until closed.
  fireEvent.click(within(detail).getByRole('button', { name: 'Note' }));
  await screen.findByRole('dialog', { name: 'Note' });
  const noteInput = screen.getByRole('textbox', { name: 'Content' });
  const usesDuringEdit = calls('clipboard_record_use').length;
  const updatesDuringEdit = calls('clipboard_record_update').length;
  expect(fireEvent.keyDown(noteInput, { key: 'ArrowDown', code: 'ArrowDown' })).toBe(true);
  expect(fireEvent.keyDown(noteInput, { key: 'd', code: 'KeyD', metaKey: true })).toBe(true);
  expect(fireEvent.keyDown(noteInput, { key: '1', code: 'Digit1', metaKey: true })).toBe(true);
  expect(calls('clipboard_record_use')).toHaveLength(usesDuringEdit);
  expect(calls('clipboard_record_update')).toHaveLength(updatesDuringEdit);
});

it('forwards detail shortcuts and macOS Command-T through clipboard_key_forward in native dual-webview mode', async () => {
  bridge.snapshot.capabilities.nativeHistory = true;
  bridge.snapshot.window.standaloneTranslationVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
  await mount('clipboard-detail');
  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe(first().text));
  act(() => detail.focus());

  expect(fireEvent.keyDown(detail, { key: 'ArrowDown', code: 'ArrowDown' })).toBe(false);
  expect(calls('clipboard_key_forward').at(-1)?.[1]).toEqual({
    event: {
      eventType: 'keydown',
      key: 'ArrowDown',
      code: 'ArrowDown',
      metaKey: false,
      ctrlKey: false,
      altKey: false,
      shiftKey: false,
      repeat: false,
      focusClipboard: true,
    },
  });

  expect(fireEvent.keyDown(detail, { key: '1', code: 'Digit1', metaKey: true })).toBe(false);
  expect(calls('clipboard_key_forward').at(-1)?.[1]).toEqual({
    event: {
      eventType: 'keydown',
      key: '1',
      code: 'Digit1',
      metaKey: true,
      ctrlKey: false,
      altKey: false,
      shiftKey: false,
      repeat: false,
      focusClipboard: false,
    },
  });

  // ⌘D acts locally on the detail record instead of forwarding blindly to the list webview.
  const updatesBefore = calls('clipboard_record_update').length;
  expect(fireEvent.keyDown(detail, { key: 'd', code: 'KeyD', metaKey: true })).toBe(false);
  await waitFor(() => expect(calls('clipboard_record_update').length).toBe(updatesBefore + 1));
  expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'bookmark', bookmarkIds: ['bm-1'] });

  expect(fireEvent.keyDown(detail, { key: 't', code: 'KeyT', metaKey: true })).toBe(false);
  expect(calls('clipboard_key_forward').at(-1)?.[1]).toEqual({
    event: {
      eventType: 'keydown',
      key: 't',
      code: 'KeyT',
      metaKey: true,
      ctrlKey: false,
      altKey: false,
      shiftKey: false,
      repeat: false,
      focusClipboard: false,
    },
  });
});

it('keeps locked detail shortcuts bound to the displayed record and opens detail-scoped Note and Delete modals', async () => {
  await open();
  const detail = pane();
  // Hovering another row while recordsBrowsing is false must not hijack shortcuts pressed in Detail.
  await windowState({ recordsBrowsing: false });
  fireEvent.mouseMove(row('second'), { clientX: 40, clientY: 120 });
  fireEvent.mouseMove(row('second'), { clientX: 46, clientY: 124 });
  act(() => detail.focus());

  const updatesBefore = calls('clipboard_record_update').length;
  expect(fireEvent.keyDown(detail, { key: 'd', code: 'KeyD', metaKey: true })).toBe(false);
  await waitFor(() => expect(calls('clipboard_record_update').length).toBe(updatesBefore + 1));
  expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'bookmark', bookmarkIds: ['bm-1'] });

  // ⌘N in Detail opens the Note editor scoped inside .clipboard-detail-slot (not the left list).
  expect(fireEvent.keyDown(detail, { key: 'n', code: 'KeyN', metaKey: true })).toBe(false);
  const noteDialog = await screen.findByRole('dialog', { name: 'Note' });
  expect(noteDialog.closest('.clipboard-detail-slot')).toBeTruthy();
  fireEvent.keyDown(noteDialog, { key: 'Escape', code: 'Escape' });
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Note' })).toBeNull());

  // ⌘⌫ in Detail for a pinned record opens the Delete confirmation inside Detail.
  first().isPinned = true;
  await emit('clipboard_changed', 2);
  act(() => detail.focus());
  expect(fireEvent.keyDown(detail, { key: 'Backspace', code: 'Backspace', metaKey: true })).toBe(false);
  const confirm = await screen.findByRole('alertdialog');
  expect(confirm.closest('.clipboard-detail-slot')).toBeTruthy();
  fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
  await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
});

it('prefers SVG viewBox over default 300x150 naturalWidth and enforces concurrency lock, error mapping, and auto-dismiss on enlarge', async () => {
  // 1) SVG viewBox beats WebKit default 300x150 naturalWidth/naturalHeight.
  const drawImage = vi.fn();
  const clearRect = vi.fn();
  const ctxSpy = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({ clearRect, drawImage } as unknown as CanvasRenderingContext2D);
  const dataUrlSpy = vi.spyOn(HTMLCanvasElement.prototype, 'toDataURL').mockReturnValue('data:image/png;base64,U1ZHVklFV0JPWA==');
  const origImage = globalThis.Image;
  class InstantImage {
    onload: (() => void) | null = null;
    onerror: (() => void) | null = null;
    set src(_value: string) { queueMicrotask(() => this.onload?.()); }
  }
  vi.stubGlobal('Image', InstantImage);
  try {
    const fakeImg = document.createElement('img');
    Object.defineProperties(fakeImg, {
      naturalWidth: { configurable: true, value: 300 },
      naturalHeight: { configurable: true, value: 150 },
    });
    const svgMarkup = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect width="24" height="24"/></svg>';
    const svgSrc = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svgMarkup)}`;
    const prepared = await prepareSmartImageForEnlarge({
      kind: 'imageData',
      sourceKind: 'svg',
      format: 'SVG',
      extension: 'svg',
    }, svgSrc, fakeImg);
    expect(prepared.naturalWidth).toBe(24);
    expect(prepared.naturalHeight).toBe(24);
    expect(prepared.vector).toBe(true);
  } finally {
    ctxSpy.mockRestore();
    dataUrlSpy.mockRestore();
    vi.stubGlobal('Image', origImage);
  }

  // 2) Image enlarge trigger locks concurrent clicks, activates ActivityBeam, maps specific errors, and auto-dismisses.
  bridge.snapshot.capabilities.nativeChrome = true;
  first().kind = 'image';
  first().text = '';
  first().width = 800;
  first().height = 600;
  first().size = 4096;
  first().characterCount = null;
  let resolveEnlarge: (() => void) | null = null;
  let enlargeError: string | null = null;
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation((name: string, args?: unknown) => {
    if (name === 'clipboard_image_enlarge') {
      if (enlargeError) return Promise.reject(enlargeError);
      return new Promise<void>((resolve) => { resolveEnlarge = resolve; });
    }
    return baseInvoke(name, args);
  });

  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-image-preview img')).toBeTruthy());
  const trigger = within(pane()).getByRole('button', { name: 'Enlarge' });

  // Double-click while in-flight triggers only one IPC call and activates ActivityBeam.
  fireEvent.click(trigger);
  fireEvent.click(trigger);
  expect(calls('clipboard_image_enlarge')).toHaveLength(1);
  expect(pane().querySelector('.activity-beam')).toBeTruthy();
  await act(async () => { resolveEnlarge?.(); });

  // Failed enlargement stays silent without floating captions and unlocks subsequent clicks.
  for (const code of ['clipboard_image_missing', 'clipboard_file_missing', 'clipboard_image_limit', 'clipboard_capture_limit']) {
    enlargeError = code;
    await act(async () => { fireEvent.click(trigger); });
    expect(pane().querySelector('.record-feedback')).toBeNull();
  }
  expect(calls('clipboard_image_enlarge')).toHaveLength(5);
});

it('syncs Meta Command hints across dual-webview even when autoPaste is disabled', async () => {
  bridge.snapshot.capabilities.nativeHistory = true;
  bridge.snapshot.capabilities.autoPaste = false;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
  await mount('clipboard-detail');
  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe(first().text));
  act(() => detail.focus());

  fireEvent.keyDown(detail, { key: 'Meta', code: 'MetaLeft', metaKey: true });
  expect(calls('clipboard_key_forward').at(-1)?.[1]).toEqual({
    event: {
      eventType: 'keydown',
      key: 'Meta',
      code: 'MetaLeft',
      metaKey: true,
      ctrlKey: false,
      altKey: false,
      shiftKey: false,
      repeat: false,
      focusClipboard: false,
    },
  });

  fireEvent.keyUp(detail, { key: 'Meta', code: 'MetaLeft', metaKey: false });
  expect(calls('clipboard_key_forward').at(-1)?.[1]).toEqual({
    event: {
      eventType: 'keyup',
      key: 'Meta',
      code: 'MetaLeft',
      metaKey: false,
      ctrlKey: false,
      altKey: false,
      shiftKey: false,
      repeat: false,
      focusClipboard: false,
    },
  });
});

it('ignores the first trusted stationary mouseMove after window blur so dismissing an overlay does not hijack detail', () => {
  let handler: ReturnType<typeof useRecordPointer> | null = null;
  function Probe() {
    handler = useRecordPointer();
    return null;
  }
  const { unmount } = render(<Probe />);
  try {
    const target = document.createElement('article');
    const onTarget = vi.fn();
    const move = (clientX: number, clientY: number, isTrusted: boolean) =>
      handler!({ clientX, clientY, buttons: 0, currentTarget: target, isTrusted } as unknown as React.MouseEvent<HTMLElement>, onTarget);

    // First trusted mousemove after window blur only seeds coordinates.
    fireEvent.blur(window);
    expect(move(60, 120, true)).toBe(false);
    expect(onTarget).not.toHaveBeenCalled();
    // Stationary coordinates remain ignored; real pointer motion fires onTarget.
    expect(move(60, 120, true)).toBe(false);
    expect(onTarget).not.toHaveBeenCalled();
    expect(move(62, 121, true)).toBe(true);
    expect(onTarget).toHaveBeenCalledTimes(1);

    // Untrusted programmatic mousemove still targets immediately after blur.
    fireEvent.blur(window);
    expect(move(80, 140, false)).toBe(true);
    expect(onTarget).toHaveBeenCalledTimes(2);

    // rearm(pos) ignores stationary coordinates (even untrusted) and consumes the next trusted jitter.
    handler!.rearm({ x: 110, y: 220 });
    expect(move(110, 220, false)).toBe(false);
    expect(move(110, 220, true)).toBe(false);
    expect(onTarget).toHaveBeenCalledTimes(2);

    handler!.rearm({ x: 110, y: 220 });
    expect(move(111, 221, true)).toBe(false);
    expect(move(120, 230, true)).toBe(true);
    expect(onTarget).toHaveBeenCalledTimes(3);

    // rearm() without coordinates clears previous coords and waits for a real motion after the first trusted sample.
    handler!.rearm(null);
    expect(move(120, 230, true)).toBe(false);
    expect(move(135, 240, true)).toBe(true);
    expect(onTarget).toHaveBeenCalledTimes(4);
  } finally {
    unmount();
  }
});

it('omits Size metadata on text records including inline SVG and data URIs, refreshes silently on background updates, and scopes detail delete confirmation', async () => {
  // 1) Inline SVG text record only shows Application, Type, Characters, and Copied (never Size, even after preview load or stale size payload).
  records = [{
    ...first(),
    kind: 'text',
    text: '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="10"/></svg>',
    width: 24,
    height: 24,
    size: 187,
    isPinned: true,
  }];
  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toContain('<svg'));
  const metadataLabels = () => [...pane().querySelectorAll('.clipboard-detail-metadata > div > span:first-child')].map((el) => el.textContent);
  expect(metadataLabels()).toEqual(['Application', 'Type', 'Characters', 'Copied']);
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="size"]')).toBeNull();
  expect(pane().querySelector('.clipboard-smart-image-img')).toBeNull();
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Preview' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-smart-image-img')).toBeTruthy());
  const img = pane().querySelector<HTMLImageElement>('.clipboard-smart-image-img')!;
  Object.defineProperties(img, {
    naturalWidth: { configurable: true, value: 150 },
    naturalHeight: { configurable: true, value: 150 },
  });
  fireEvent.load(img);
  expect(metadataLabels()).toEqual(['Application', 'Type', 'Characters', 'Copied']);
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="size"]')).toBeNull();

  // 2) data:image/* text record also strictly shows only the 4 text metadata rows.
  records = [{
    ...first(),
    kind: 'text',
    text: 'data:image/png;base64,iVBORw0KGgo=',
    characterCount: 34,
    isPinned: true,
  }];
  await emit('clipboard_changed', 2);
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-metadata [data-meta="characters"] > span:last-child')?.textContent).toBe('34'));
  expect(metadataLabels()).toEqual(['Application', 'Type', 'Characters', 'Copied']);
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="size"]')).toBeNull();

  // 3) Background clipboard_changed refreshes detail without flipping data-switching on or disabling buttons.
  const deleteBtn = within(pane()).getByRole<HTMLButtonElement>('button', { name: 'Delete' });
  expect(deleteBtn.disabled).toBe(false);
  let resolveSilent: ((value: unknown) => void) | null = null;
  const origInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation((name: string, args?: unknown) => {
    if (name === 'clipboard_record_detail') {
      return new Promise((resolve) => { resolveSilent = resolve; });
    }
    return origInvoke(name, args);
  });
  await emit('clipboard_changed', undefined);
  expect(pane().hasAttribute('data-switching')).toBe(false);
  expect(deleteBtn.disabled).toBe(false);
  await act(async () => { resolveSilent?.({ ...first() }); });
  bridge.invoke.mockImplementation(origInvoke);

  // 4) Detail delete confirm mounts scoped inside .clipboard-detail-slot and locks cross-webview editing.
  fireEvent.click(deleteBtn);
  const dialog = await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
  expect(document.querySelector('.clipboard-detail-slot')?.contains(dialog)).toBe(true);
  expect(calls('records_editor_set').at(-1)?.[1]).toEqual({ dirty: false, open: true });
  fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));
  await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
  expect(calls('records_editor_set').at(-1)?.[1]).toEqual({ dirty: false, open: false });
});

it('formats byte sizes cleanly, guards loading detail actions, and traps Tab in scoped delete confirm', async () => {
  // 1) Sub-1KB file size renders in bytes (B) rather than 0.x KB.
  records = [{ ...first(), kind: 'files', text: JSON.stringify(['/tmp/tiny.txt']), size: 512, files: [{ path: '/tmp/tiny.txt', name: 'tiny.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null }], isPinned: true }];
  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-metadata')?.textContent).toContain('512 B'));

  // 3) Interactive toolbar and smart-detail buttons keep focus on mousedown instead of stealing it to the detail section,
  //    while clicking non-interactive panel background focuses the detail section.
  const pinBtn = within(pane()).getByRole('button', { name: 'Unpin' });
  act(() => pinBtn.focus());
  expect(document.activeElement).toBe(pinBtn);
  fireEvent.mouseDown(pinBtn);
  expect(document.activeElement).toBe(pinBtn);
  const revealBtn = within(pane()).getByRole('button', { name: 'Open: tiny.txt' });
  const revealSvg = revealBtn.querySelector('svg')!;
  const svgDown = new MouseEvent('mousedown', { bubbles: true, cancelable: true });
  revealSvg.dispatchEvent(svgDown);
  expect(svgDown.defaultPrevented).toBe(false);
  expect(document.activeElement).not.toBe(pane());
  fireEvent.mouseDown(pane().querySelector('.clipboard-detail-metadata')!);
  expect(document.activeElement).toBe(pane());

  // 4) Scoped delete confirm traps Tab/Shift+Tab between Cancel and Delete.
  const deleteBtn = within(pane()).getByRole('button', { name: 'Delete' });
  fireEvent.click(deleteBtn);
  const dialog = await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
  const cancelBtn = within(dialog).getByRole('button', { name: 'Cancel' });
  const confirmBtn = within(dialog).getByRole('button', { name: 'Delete' });
  act(() => confirmBtn.focus());
  fireEvent.keyDown(confirmBtn, { key: 'Tab', code: 'Tab' });
  expect(document.activeElement).toBe(cancelBtn);
  fireEvent.keyDown(cancelBtn, { key: 'Tab', code: 'Tab', shiftKey: true });
  expect(document.activeElement).toBe(confirmBtn);
  fireEvent.click(cancelBtn);
  await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());

  // 5) While detail is loading, CLIPBOARD_DETAIL_ACTION_EVENT still calls preventDefault so shortcuts never leak to the list.
  const origInvoke = bridge.invoke.getMockImplementation()!;
  let releaseDetail: ((value: unknown) => void) | null = null;
  bridge.invoke.mockImplementation((name: string, args?: unknown) => {
    if (name === 'clipboard_record_detail') return new Promise((resolve) => { releaseDetail = resolve; });
    return origInvoke(name, args);
  });
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'second' });
  const actionEvent = new CustomEvent('nami:clipboard-detail-action', { detail: 'delete', cancelable: true });
  window.dispatchEvent(actionEvent);
  expect(actionEvent.defaultPrevented).toBe(true);
  await act(async () => { releaseDetail?.({ ...first(), id: 'second' }); });
  bridge.invoke.mockImplementation(origInvoke);
});

it('reuses a single clipboard_changed subscription across detail switches and skips redundant open_target IPC when bundled', async () => {
  records = [
    { ...first(), id: 'first', text: 'https://example.test/one', openTargetKind: 'link' },
    { ...first(), id: 'second', text: 'plain without target', openTargetKind: null },
  ];
  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toContain('example.test/one'));
  expect(within(pane()).getByRole('button', { name: 'Open Link' })).toBeTruthy();
  const listenersAfterFirst = bridge.listeners.get('clipboard_changed')?.size ?? 0;

  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'second' });
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toContain('plain without target'));
  expect(within(pane()).queryByRole('button', { name: 'Open Link' })).toBeNull();
  expect(bridge.listeners.get('clipboard_changed')?.size ?? 0).toBe(listenersAfterFirst);
  expect(calls('clipboard_open_target')).toHaveLength(0);
});

it('serves revisited detail records immediately from session LRU cache without blanking the body', async () => {
  records = [
    { ...first(), id: 'first', text: 'First detail content', openTargetKind: null },
    { ...first(), id: 'second', text: 'Second detail content', openTargetKind: null },
  ];
  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('First detail content'));
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'second' });
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Second detail content'));

  let resolveRevalidate: ((value: ClipboardDetailData) => void) | null = null;
  fetchDetail = () => new Promise((resolve) => { resolveRevalidate = resolve; });
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'first' });
  // Cached record renders immediately with zero blank flicker even while background revalidation is in flight.
  expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('First detail content');
  expect(pane().getAttribute('aria-busy')).toBe('false');
  await act(async () => { resolveRevalidate?.(structuredClone(records[0])); });
  expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('First detail content');
});

it('refreshes a scrolled left clipboard list immediately when pinning or unpinning from the detail pane while still deferring background captures', async () => {
  await open();
  const list = document.querySelector<HTMLElement>('.clipboard-panel .history-list')!;
  const pinnedContainer = document.querySelector<HTMLElement>('.clipboard-panel .history-pinned')!;
  list.scrollTop = 120;
  fireEvent.scroll(list);
  expect(pinnedContainer.contains(row('first'))).toBe(false);
  expect(row('first').classList.contains('pinned')).toBe(false);
  expect(within(pane()).getByRole('button', { name: 'Pin' }).getAttribute('aria-pressed')).toBe('false');

  // Pinning from the detail pane must immediately move the row into the left pinned section without scrolling back to top.
  fireEvent.click(within(pane()).getByRole('button', { name: 'Pin' }));
  await waitFor(() => expect(pinnedContainer.contains(row('first'))).toBe(true));
  expect(row('first').classList.contains('pinned')).toBe(true);
  expect(within(pane()).getByRole('button', { name: 'Unpin' }).getAttribute('aria-pressed')).toBe('true');

  // Unpinning from the detail pane while the unpinned list stays scrolled must immediately leave the pinned section.
  list.scrollTop = 120;
  fireEvent.scroll(list);
  fireEvent.click(within(pane()).getByRole('button', { name: 'Unpin' }));
  await waitFor(() => expect(pinnedContainer.contains(row('first'))).toBe(false));
  expect(row('first').classList.contains('pinned')).toBe(false);
  expect(within(pane()).getByRole('button', { name: 'Pin' }).getAttribute('aria-pressed')).toBe('false');

  // Passive background captures (plain numeric revision) still defer while the left list is scrolled.
  const queriesBeforeCapture = calls('clipboard_query').length;
  records.unshift({ ...first(), id: 'bg-copy', text: 'Background copy', isPinned: false });
  await emit('clipboard_changed', 99);
  expect(calls('clipboard_query')).toHaveLength(queriesBeforeCapture);
  expect(row('bg-copy')).toBeNull();
});

it('suppresses detail toolbar and smart-card hover tooltips during window drag, cross-webview move, and divider resize until real pointer motion', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    first().text = 'https://example.com/path?utm_source=test&q=1';
    await open();
    const detailPane = pane();
    const toolbar = detailPane.querySelector<HTMLElement>('.clipboard-detail-toolbar')!;
    const pinButton = await within(detailPane).findByRole('button', { name: 'Pin' });
    const urlCopyButton = await within(detailPane).findByRole('button', { name: 'Copy Link' });

    // Clipboard detail icon buttons never render tooltip bubbles.
    fireEvent.mouseOver(pinButton);
    expect(screen.queryByRole('tooltip')).toBeNull();

    // Pressing the detail toolbar drag region activates windowMoving immediately.
    fireEvent.pointerDown(toolbar, { button: 0, detail: 1 });
    fireEvent.mouseDown(toolbar, { button: 0, detail: 1 });
    expect(document.documentElement.dataset.windowMoving).toBe('true');
    expect(screen.queryByRole('tooltip')).toBeNull();

    // Dragging across detail toolbar or smart-card copy buttons keeps windowMoving set and pops no bubbles.
    fireEvent.pointerOver(pinButton, { buttons: 1 });
    fireEvent.mouseOver(pinButton, { buttons: 1 });
    fireEvent.pointerOver(urlCopyButton, { buttons: 1 });
    fireEvent.mouseOver(urlCopyButton, { buttons: 1 });
    expect(screen.queryByRole('tooltip')).toBeNull();

    // Cross-webview drag (left pane dragged -> detail webview only receives nami:window-moving / nami:window-moved / nami:window-resized)
    // followed by WebKit's synthetic pointerover/mouseover (buttons=0, no pointermove) stays suppressed.
    fireEvent(window, new Event('nami:window-moving'));
    fireEvent(window, new Event('nami:window-moved'));
    fireEvent(window, new Event('nami:window-resized'));
    fireEvent.pointerOver(urlCopyButton, { buttons: 0 });
    fireEvent.mouseOver(urlCopyButton, { buttons: 0 });
    expect(document.documentElement.dataset.windowMoving).toBe('true');
    expect(screen.queryByRole('tooltip')).toBeNull();

    // Pressed pointermove (dragging) keeps windowMoving active.
    fireEvent.pointerMove(urlCopyButton, { buttons: 1, clientX: 240, clientY: 160 });
    fireEvent.pointerOver(urlCopyButton, { buttons: 1 });
    expect(document.documentElement.dataset.windowMoving).toBe('true');
    expect(screen.queryByRole('tooltip')).toBeNull();

    // Without real unpressed pointermove, CSS data-window-moving remains set even after the synthetic-over settle window.
    await act(async () => { vi.advanceTimersByTime(100); });
    expect(document.documentElement.dataset.windowMoving).toBe('true');
    expect(screen.queryByRole('tooltip')).toBeNull();

    // A real unpressed pointermove unlocks CSS :hover immediately while keeping icons free of tooltip bubbles.
    fireEvent.pointerMove(urlCopyButton, { buttons: 0, clientX: 242, clientY: 160 });
    expect(document.documentElement.dataset.windowMoving).toBeUndefined();
    expect(screen.queryByRole('tooltip')).toBeNull();
  } finally {
    vi.useRealTimers();
  }
});

it('uses Send icon and Send Email label for email targets and isolates detail chrome selection in CSS (C11, C12)', async () => {
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    text: 'hello@example.com',
    openTargetKind: 'email',
  };
  direct();
  const emailBtn = await within(pane()).findByRole('button', { name: 'Send Email' });
  expect(emailBtn.querySelector('svg.lucide-send')).toBeTruthy();
  expect(emailBtn.querySelector('svg.lucide-mail')).toBeNull();
  expect(within(pane()).queryByRole('button', { name: 'Open Email' })).toBeNull();
  expect(within(pane()).queryByRole('button', { name: 'Open target' })).toBeNull();
  expect(within(pane()).queryByRole('button', { name: 'Translate' })).toBeNull();
  const stylesCss = readFileSync('src/styles.css', 'utf8');
  const clipboardCss = readFileSync('src/clipboard/clipboard.css', 'utf8');
  expect(clipboardCss).toMatch(/\.clipboard-detail\.history-panel\s*\{[^}]*user-select:\s*none/);
  expect(stylesCss).toMatch(/\.clipboard-detail-text\s*\{[^}]*user-select:\s*text/);
});

it('displays full local Copied timestamp row at the bottom of detail metadata across kinds and locales', async () => {
  const sampleDate = '2026-11-16T09:05:07Z';
  const expectedTime = formatLocalTimestamp(new Date(sampleDate));
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    text: 'Timestamp metadata sample',
    characterCount: 25,
    date: sampleDate,
  };
  const rendered = direct();

  const metadataLabels = (root: HTMLElement) => Array.from(root.querySelectorAll('.clipboard-detail-metadata > div > span:first-child'), (el) => el.textContent);
  await waitFor(() => expect(metadataLabels(pane())).toEqual(['Application', 'Type', 'Characters', 'Copied']));
  const copiedTime = pane().querySelector('.clipboard-detail-metadata [data-meta="copied"] > time')!;
  expect(copiedTime).toBeTruthy();
  expect(copiedTime.getAttribute('datetime')).toBe(sampleDate);
  expect(copiedTime.textContent).toBe(expectedTime);
  expect(copiedTime.getAttribute('title')).toBeNull();

  // Image record shows Copied on both Image and Text (OCR) tabs.
  const imageDate = '2025-02-03T14:25:36Z';
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'image',
    text: '',
    date: imageDate,
    width: 640,
    height: 480,
    size: 4096,
    characterCount: null,
    imageIndexStatus: 'indexed',
    ocrText: 'Recognized OCR text',
  };
  await emit('clipboard_changed', 2);
  await waitFor(() => expect(metadataLabels(pane())).toEqual(['Application', 'Type', 'Size', 'Copied']));
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="size"] > span:last-child')?.textContent).toBe('640 × 480 · 4 KB');
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="copied"] > time')?.textContent).toBe(formatLocalTimestamp(new Date(imageDate)));
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Text' }));
  await waitFor(() => expect(metadataLabels(pane())).toEqual(['Application', 'Type', 'Characters', 'Copied']));
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="copied"] > time')?.textContent).toBe(formatLocalTimestamp(new Date(imageDate)));

  // Single file record omits Count and shows Copied below Size.
  const filesDate = '2024-07-08T01:02:03Z';
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'files',
    text: '[]',
    date: filesDate,
    width: null,
    height: null,
    size: 2048,
    characterCount: null,
    files: [{ path: '/tmp/report.pdf', name: 'report.pdf', exists: true, isDir: false, isImage: false, iconDataUrl: null }],
  };
  await emit('clipboard_changed', 3);
  await waitFor(() => expect(metadataLabels(pane())).toEqual(['Application', 'Type', 'Size', 'Copied']));
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="count"]')).toBeNull();
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="copied"] > time')?.textContent).toBe(formatLocalTimestamp(new Date(filesDate)));

  // Multi-file record shows Count right below Type and omits Size even if size is present.
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'files',
    text: '[]',
    date: filesDate,
    width: null,
    height: null,
    size: 4096,
    characterCount: null,
    files: [
      { path: '/tmp/a.txt', name: 'a.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null },
      { path: '/tmp/b.txt', name: 'b.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null },
      { path: '/tmp/c.txt', name: 'c.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null },
    ],
  };
  await emit('clipboard_changed', 4);
  await waitFor(() => expect(metadataLabels(pane())).toEqual(['Application', 'Type', 'Count', 'Copied']));
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="count"] > span:last-child')?.textContent).toBe('3');
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="size"]')).toBeNull();

  // Multi-folder / mixed record without total size shows Type, Count, and Copied.
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'files',
    text: '[]',
    date: filesDate,
    width: null,
    height: null,
    size: null,
    characterCount: null,
    files: [
      { path: '/tmp/opencode', name: 'opencode', exists: true, isDir: true, isImage: false, iconDataUrl: null },
      { path: '/tmp/Nami', name: 'Nami', exists: true, isDir: false, isImage: false, iconDataUrl: null },
    ],
  };
  await emit('clipboard_changed', 5);
  await waitFor(() => expect(metadataLabels(pane())).toEqual(['Application', 'Type', 'Count', 'Copied']));
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="count"] > span:last-child')?.textContent).toBe('2');

  // Single folder without size still renders 4 rows with Count: 1.
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'files',
    text: '[]',
    date: filesDate,
    width: null,
    height: null,
    size: null,
    characterCount: null,
    files: [
      { path: '/tmp/opencode', name: 'opencode', exists: true, isDir: true, isImage: false, iconDataUrl: null },
    ],
  };
  await emit('clipboard_changed', 51);
  await waitFor(() => expect(metadataLabels(pane())).toEqual(['Application', 'Type', 'Count', 'Copied']));
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="count"] > span:last-child')?.textContent).toBe('1');

  // Invalid date omits the Copied row cleanly instead of rendering NaN.
  records[1] = { ...first(), id: 'first', kind: 'text', text: 'Invalid timestamp record', size: null, files: [], characterCount: 24, date: 'not-a-date' };
  await emit('clipboard_changed', 6);
  await waitFor(() => expect(metadataLabels(pane())).toEqual(['Application', 'Type', 'Characters']));
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="copied"]')).toBeNull();

  // Simplified Chinese renders 类型, 复制时间 and 数量.
  rendered.unmount();
  records[1] = { ...first(), id: 'first', kind: 'text', text: '中文时间测试', characterCount: 6, date: sampleDate };
  const zhSnapshot = {
    ...bridge.snapshot,
    locale: 'zh-CN' as const,
    window: { ...bridge.snapshot.window, clipboardVisible: true, clipboardDetailVisible: true, clipboardDetailId: 'first' },
  };
  render(<ClipboardDetail snapshot={zhSnapshot} native t={translator('zh-CN')} command={async () => {}} activity={vi.fn()} />);
  const zhPane = screen.getByRole('region', { name: '剪贴板预览' });
  await waitFor(() => expect(metadataLabels(zhPane)).toEqual(['来源应用', '类型', '字符数', '复制时间']));
  expect(zhPane.querySelector('.clipboard-detail-metadata [data-meta="copied"] > time')?.textContent).toBe(expectedTime);

  records[1] = {
    ...first(),
    id: 'first',
    kind: 'files',
    text: '[]',
    date: filesDate,
    width: null,
    height: null,
    size: 4096,
    characterCount: null,
    files: [
      { path: '/tmp/opencode', name: 'opencode', exists: true, isDir: true, isImage: false, iconDataUrl: null },
      { path: '/tmp/Nami', name: 'Nami', exists: true, isDir: false, isImage: false, iconDataUrl: null },
      { path: '/tmp/LenSnip', name: 'LenSnip', exists: true, isDir: true, isImage: false, iconDataUrl: null },
    ],
  };
  await emit('clipboard_changed', 7);
  await waitFor(() => expect(metadataLabels(zhPane)).toEqual(['来源应用', '类型', '数量', '复制时间']));
  expect(zhPane.querySelector('.clipboard-detail-metadata [data-meta="count"] > span:last-child')?.textContent).toBe('3');
  expect(zhPane.querySelector('.clipboard-detail-metadata [data-meta="size"]')).toBeNull();
});

it('displays all 6 record types in detail Type metadata in English and zh-CN and updates after editing', async () => {
  const sampleDate = '2026-12-01T08:15:30Z';
  records[1] = { ...first(), id: 'first', kind: 'text', textSubtype: 'link', text: 'https://example.test/docs', characterCount: 25, date: sampleDate };
  const snapshot = {
    ...bridge.snapshot,
    window: { ...bridge.snapshot.window, clipboardVisible: true, clipboardDetailVisible: true, clipboardDetailId: 'first' },
  };
  const rendered = render(<ClipboardDetail snapshot={snapshot} native t={translator('en')} command={async () => {}} activity={vi.fn()} />);
  const typeValue = (root: HTMLElement) => root.querySelector('.clipboard-detail-metadata [data-meta="type"] > span:last-child')?.textContent;

  await waitFor(() => expect(typeValue(pane())).toBe('Text · Link'));
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="characters"] > span:last-child')?.textContent).toBe('25');
  expect(pane().querySelector('.clipboard-detail-text svg')).toBeNull();

  records[1] = { ...first(), id: 'first', kind: 'text', textSubtype: 'email', text: 'team@example.test', characterCount: 17, date: sampleDate };
  await emit('clipboard_changed', 2);
  await waitFor(() => expect(typeValue(pane())).toBe('Text · Email'));
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="characters"] > span:last-child')?.textContent).toBe('17');
  expect(pane().querySelector('.clipboard-detail-text svg')).toBeNull();

  records[1] = { ...first(), id: 'first', kind: 'text', textSubtype: 'color', text: '#ff6b00', characterCount: 7, date: sampleDate };
  await emit('clipboard_changed', 3);
  await waitFor(() => expect(typeValue(pane())).toBe('Text · Color'));
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="characters"] > span:last-child')?.textContent).toBe('7');

  // Text records with stored rich formatting use unified Text type label and keep Characters.
  records[1] = { ...first(), id: 'first', kind: 'text', textSubtype: undefined, text: 'Formatted note', hasRichText: true, characterCount: 14, date: sampleDate };
  await emit('clipboard_changed', 4);
  await waitFor(() => expect(typeValue(pane())).toBe('Text'));
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="characters"] > span:last-child')?.textContent).toBe('14');

  // Image and File/Files records show Type and combined Size (for images/image files), omitting Characters.
  records[1] = { ...first(), id: 'first', kind: 'image', text: '', characterCount: null, width: 690, height: 398, size: 1_153_434, date: sampleDate };
  await emit('clipboard_changed', 5);
  await waitFor(() => expect(typeValue(pane())).toBe('Image'));
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="size"] > span:last-child')?.textContent).toBe('690 × 398 · 1.1 MB');
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="characters"]')).toBeNull();

  records[1] = { ...first(), id: 'first', kind: 'files', text: '["/tmp/a.png"]', files: [{ path: '/tmp/a.png', name: 'a.png', exists: true, isDir: false, isImage: true, iconDataUrl: null }], characterCount: null, width: 690, height: 398, size: 1_153_434, date: sampleDate };
  await emit('clipboard_changed', 6);
  await waitFor(() => expect(typeValue(pane())).toBe('File · Image'));
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="size"] > span:last-child')?.textContent).toBe('690 × 398 · 1.1 MB');
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="characters"]')).toBeNull();

  records[1] = { ...first(), id: 'first', kind: 'files', text: '["/tmp/a.txt"]', files: [{ path: '/tmp/a.txt', name: 'a.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null }], characterCount: null, size: 12, date: sampleDate };
  await emit('clipboard_changed', 6.5);
  await waitFor(() => expect(typeValue(pane())).toBe('File'));

  records[1] = { ...first(), id: 'first', kind: 'files', text: '["/tmp/a.png","/tmp/b.jpg"]', files: [{ path: '/tmp/a.png', name: 'a.png', exists: true, isDir: false, isImage: true, iconDataUrl: null }, { path: '/tmp/b.jpg', name: 'b.jpg', exists: true, isDir: false, isImage: true, iconDataUrl: null }], characterCount: null, size: 24, date: sampleDate };
  await emit('clipboard_changed', 6.75);
  await waitFor(() => expect(typeValue(pane())).toBe('Files'));

  records[1] = { ...first(), id: 'first', kind: 'files', text: '["/tmp/a.txt","/tmp/b.txt"]', files: [{ path: '/tmp/a.txt', name: 'a.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null }, { path: '/tmp/b.txt', name: 'b.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null }], characterCount: null, size: 24, date: sampleDate };
  await emit('clipboard_changed', 7);
  await waitFor(() => expect(typeValue(pane())).toBe('Files'));
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="count"] > span:last-child')?.textContent).toBe('2');
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="size"]')).toBeNull();

  // Editing plain text from Link to ordinary text updates Type immediately to Text.
  records[1] = { ...first(), id: 'first', kind: 'text', textSubtype: 'link', text: 'https://example.test/edit', characterCount: 25, date: sampleDate };
  await emit('clipboard_changed', 8);
  await waitFor(() => expect(typeValue(pane())).toBe('Text · Link'));
  fireEvent.click(within(pane()).getByRole('button', { name: 'Note' }));
  const contentBox = await screen.findByRole('textbox', { name: 'Content' });
  fireEvent.change(contentBox, { target: { value: 'Plain text note' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(typeValue(pane())).toBe('Text'));

  // Chinese locale renders 文本 / 图片 / 文件 / 文本 · 网址 / 文本 · 邮箱 / 文本 · 色值.
  rendered.unmount();
  const zhSnapshot = {
    ...bridge.snapshot,
    locale: 'zh-CN' as const,
    window: { ...bridge.snapshot.window, clipboardVisible: true, clipboardDetailVisible: true, clipboardDetailId: 'first' },
  };
  records[1] = { ...first(), id: 'first', kind: 'text', textSubtype: 'link', text: 'https://example.test', characterCount: 20, date: sampleDate };
  render(<ClipboardDetail snapshot={zhSnapshot} native t={translator('zh-CN')} command={async () => {}} activity={vi.fn()} />);
  const zhPane = screen.getByRole('region', { name: '剪贴板预览' });
  await waitFor(() => expect(typeValue(zhPane)).toBe('文本 · 链接'));

  records[1] = { ...first(), id: 'first', kind: 'text', textSubtype: 'email', text: 'team@example.test', characterCount: 17, date: sampleDate };
  await emit('clipboard_changed', 9);
  await waitFor(() => expect(typeValue(zhPane)).toBe('文本 · 邮箱'));

  records[1] = { ...first(), id: 'first', kind: 'text', textSubtype: 'color', text: 'rgb(12 34 56)', characterCount: 13, date: sampleDate };
  await emit('clipboard_changed', 10);
  await waitFor(() => expect(typeValue(zhPane)).toBe('文本 · 色值'));

  records[1] = { ...first(), id: 'first', kind: 'text', textSubtype: undefined, text: '普通文本', hasRichText: true, characterCount: 4, date: sampleDate };
  await emit('clipboard_changed', 11);
  await waitFor(() => expect(typeValue(zhPane)).toBe('文本'));

  records[1] = { ...first(), id: 'first', kind: 'image', text: '', characterCount: null, date: sampleDate };
  await emit('clipboard_changed', 12);
  await waitFor(() => expect(typeValue(zhPane)).toBe('图片'));

  records[1] = { ...first(), id: 'first', kind: 'files', text: '["/tmp/a.txt"]', files: [{ path: '/tmp/a.txt', name: 'a.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null }], characterCount: null, date: sampleDate };
  await emit('clipboard_changed', 13);
  await waitFor(() => expect(typeValue(zhPane)).toBe('文件'));

  records[1] = { ...first(), id: 'first', kind: 'files', text: '["/tmp/a.png"]', files: [{ path: '/tmp/a.png', name: 'a.png', exists: true, isDir: false, isImage: true, iconDataUrl: null }], characterCount: null, date: sampleDate };
  await emit('clipboard_changed', 14);
  await waitFor(() => expect(typeValue(zhPane)).toBe('文件 · 图片'));
});

it('loads detail link preview image and places webpage title inside the URL card with copy action, keeping footer metadata fixed', async () => {
  const sampleDate = '2026-11-24T00:05:00Z';
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    textSubtype: 'link',
    text: 'https://x.com/CatGodSandHive/status/2122118956232388907?utm_source=test',
    characterCount: 71,
    date: sampleDate,
  };
  let previewResponse: { title: string | null; imageUrl: string | null } = {
    title: 'CatGod on X',
    imageUrl: 'nami-media://localhost/link-preview/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa?v=1',
  };
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation((name: string, args?: unknown) => {
    if (name === 'clipboard_link_preview_get') return Promise.resolve(previewResponse);
    return baseInvoke(name, args);
  });

  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
  await mount('clipboard');

  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(calls('clipboard_link_preview_get')).toHaveLength(1));
  expect(calls('clipboard_link_preview_get')[0][1]).toEqual({ recordId: 'first', requestId: expect.any(Number) });

  const img = await waitFor(() => {
    const el = detail.querySelector<HTMLImageElement>('.clipboard-link-preview-image');
    expect(el).toBeTruthy();
    return el!;
  });
  expect(img.getAttribute('src')).toBe(previewResponse.imageUrl);
  expect(img.getAttribute('draggable')).toBe('false');

  // Webpage Title renders inside the URL smart card (not the bottom metadata footer) and supports one-click copy.
  expect(detail.querySelector('.clipboard-detail-metadata [data-meta="title"]')).toBeNull();
  const cardTitle = detail.querySelector('.clipboard-smart-url [data-meta="title"]');
  expect(cardTitle?.querySelector('.clipboard-smart-value')?.textContent).toBe('CatGod on X');
  fireEvent.click(within(cardTitle as HTMLElement).getByRole('button', { name: 'Copy Title' }));
  await waitFor(() => expect(calls('clipboard_text_copy')).toHaveLength(1));
  expect(calls('clipboard_text_copy')[0][1]).toEqual({ text: 'CatGod on X' });

  // Image error collapses preview stage without error feedback while keeping Title in the URL card.
  fireEvent.error(img);
  await waitFor(() => expect(detail.querySelector('.clipboard-link-preview-stage')).toBeNull());
  expect(detail.querySelector('.record-feedback')).toBeNull();
  expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('CatGod on X');

  // Turning off link previews removes the embedded URL card, renders raw URL text directly, and skips fetching.
  previewResponse = { title: 'Should Not Fetch', imageUrl: 'nami-media://localhost/link-preview/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb?v=2' };
  await emit('clipboard_controls_changed', { ...bridge.snapshot.clipboardControls, linkPreviewEnabled: false });
  await waitFor(() => expect(detail.querySelector('.clipboard-smart-url')).toBeNull());
  expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('https://x.com/CatGodSandHive/status/2122118956232388907?utm_source=test');
  expect(detail.querySelector('.clipboard-link-preview-stage')).toBeNull();
  expect(calls('clipboard_link_preview_get')).toHaveLength(1);
});

it('renders pure link, email, and color records cleanly with standalone Title card when the URL has no query params', async () => {
  const sampleDate = '2026-11-24T00:05:00Z';
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    textSubtype: 'link',
    text: 'https://github.com/atheboron/opencode-skills-tui',
    hasRichText: true,
    characterCount: 48,
    date: sampleDate,
  };
  const previewResponse = {
    title: 'GitHub - atheboron/opencode-skills-tui',
    imageUrl: 'nami-media://localhost/link-preview/cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc?v=3',
  };
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation((name: string, args?: unknown) => {
    if (name === 'clipboard_link_preview_get') return Promise.resolve(previewResponse);
    return baseInvoke(name, args);
  });

  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
  await mount('clipboard');

  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(calls('clipboard_link_preview_get')).toHaveLength(1));
  const img = await waitFor(() => {
    const el = detail.querySelector<HTMLImageElement>('.clipboard-link-preview-image');
    expect(el).toBeTruthy();
    return el!;
  });
  expect(img.getAttribute('src')).toBe(previewResponse.imageUrl);
  expect(detail.querySelector('.clipboard-detail-rich')).toBeNull();
  expect(within(detail).queryByRole('group', { name: 'Preview Format' })).toBeNull();
  expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('https://github.com/atheboron/opencode-skills-tui');
  expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe(previewResponse.title);
  expect(detail.querySelector('.clipboard-detail-metadata [data-meta="type"] > span:last-child')?.textContent).toBe('Text · Link');

  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    textSubtype: 'email',
    text: 'team@example.com',
    hasRichText: true,
    characterCount: 16,
    date: sampleDate,
  };
  await emit('clipboard_changed', 2);
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('team@example.com'));
  expect(detail.querySelector('.clipboard-detail-rich')).toBeNull();
  expect(within(detail).queryByRole('group', { name: 'Preview Format' })).toBeNull();
  expect(detail.querySelector('.clipboard-detail-metadata [data-meta="type"] > span:last-child')?.textContent).toBe('Text · Email');

  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    textSubtype: 'color',
    text: '#0ea5e9',
    hasRichText: true,
    characterCount: 7,
    date: sampleDate,
  };
  await emit('clipboard_changed', 3);
  await waitFor(() => expect(detail.querySelector('.clipboard-smart-color')).toBeTruthy());
  expect(detail.querySelector('.clipboard-detail-rich')).toBeNull();
  expect(within(detail).queryByRole('group', { name: 'Preview Format' })).toBeNull();
  expect(detail.querySelector('.clipboard-detail-metadata [data-meta="type"] > span:last-child')?.textContent).toBe('Text · Color');
});

it.each([
  ['link', 'https://example.test/padded', 'example.test', '\n'.repeat(PREVIEW_MAX_TOTAL_BYTES)],
  ['email', 'mailto:team@example.com', 'team', '\u3000'.repeat(Math.ceil(PREVIEW_MAX_PARAGRAPH_BYTES / 3))],
  ['color', '#0ea5e9', null, ' '.repeat(PREVIEW_MAX_PARAGRAPH_BYTES)],
] as const)('keeps the %s detail core visible when edge padding exceeds the preview budget', async (kind, core, styled, padding) => {
  const raw = `${padding}\u200b${core}\u2060${padding}`;
  first().text = raw;
  first().characterCount = raw.length;
  direct();
  const detail = pane();
  const preview = () => detail.querySelector('.clipboard-detail-text');
  await waitFor(() => expect(preview()?.getAttribute('data-content-kind')).toBe(kind));
  expect(preview()?.textContent?.length).toBe(core.length);
  expect(preview()?.textContent).toBe(core);
  expect(preview()?.querySelector('.clipboard-link-host')?.textContent ?? null).toBe(styled);
  if (kind === 'link') {
    fireEvent.click(within(detail).getByRole('button', { name: 'Copy Link' }));
    await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: raw }));
  }
  fireEvent.click(within(detail).getByRole('button', { name: /^Copy$/ }));
  await waitFor(() => expect(calls('clipboard_record_copy').at(-1)?.[1]).toMatchObject({ recordId: 'first' }));
});

it('detail view skips network link preview for ftp:// and mailto:, previews bare domains, and keeps filenames/package versions as Text', async () => {
  const sampleDate = '2026-12-02T12:00:00Z';
  const original = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_link_preview_get') {
      return { title: 'GitHub Bare Domain', imageUrl: null };
    }
    return original(name, args);
  });

  // 1. ftp:// belongs to Text (not Link), never triggers clipboard_link_preview_get, and supports Translate.
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    textSubtype: undefined,
    text: 'ftp://ftp.example.com/pub/release.tar.gz',
    characterCount: 40,
    date: sampleDate,
  };
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
  await mount('clipboard');
  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('ftp://ftp.example.com/pub/release.tar.gz'));
  expect(detail.querySelector('.clipboard-detail-metadata [data-meta="type"] > span:last-child')?.textContent).toBe('Text');
  expect(detail.querySelector('.clipboard-detail-metadata [data-meta="characters"] > span:last-child')?.textContent).toBe('40');
  expect(within(detail).getByRole('button', { name: 'Translate' })).toBeTruthy();
  await new Promise((resolve) => window.setTimeout(resolve, 260));
  expect(calls('clipboard_link_preview_get')).toHaveLength(0);

  // 2. mailto: is classified as Email (no translate, keeps character count, no link preview).
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    textSubtype: 'email',
    text: 'mailto:team@example.com',
    characterCount: 23,
    date: sampleDate,
  };
  await emit('clipboard_changed', 2);
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('mailto:team@example.com'));
  expect(detail.querySelector('.clipboard-detail-metadata [data-meta="type"] > span:last-child')?.textContent).toBe('Text · Email');
  expect(detail.querySelector('.clipboard-detail-metadata [data-meta="characters"] > span:last-child')?.textContent).toBe('23');
  expect(within(detail).queryByRole('button', { name: 'Translate' })).toBeNull();
  await new Promise((resolve) => window.setTimeout(resolve, 260));
  expect(calls('clipboard_link_preview_get')).toHaveLength(0);

  // 3. Bare domain github.com/atheboron/nami triggers link preview and renders webpage Title card.
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    textSubtype: 'link',
    text: 'github.com/atheboron/nami',
    characterCount: 25,
    date: sampleDate,
  };
  await emit('clipboard_changed', 3);
  await waitFor(() => expect(calls('clipboard_link_preview_get')).toHaveLength(1));
  await waitFor(() => expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('GitHub Bare Domain'));

  // 4. Conflicting filename README.md and package version react@19.3.1 remain Text with Characters and Translate.
  for (const [rev, sample] of [[4, 'README.md'], [5, 'react@19.3.1']] as const) {
    records[1] = {
      ...first(),
      id: 'first',
      kind: 'text',
      textSubtype: undefined,
      text: sample,
      characterCount: sample.length,
      date: sampleDate,
    };
    await emit('clipboard_changed', rev);
    await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe(sample));
    expect(detail.querySelector('.clipboard-detail-metadata [data-meta="type"] > span:last-child')?.textContent).toBe('Text');
    expect(detail.querySelector('.clipboard-detail-metadata [data-meta="characters"]')).toBeTruthy();
    expect(within(detail).getByRole('button', { name: 'Translate' })).toBeTruthy();
  }
});

it('renders Stage 1 title and cross-domain Target URL immediately, ignores stale events, and merges Stage 2 cover image', async () => {
  const sampleDate = '2026-12-02T13:00:00Z';
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    textSubtype: 'link',
    text: 'https://t.co/short123',
    characterCount: 21,
    date: sampleDate,
  };
  const stage2ImageUrl = 'nami-media://localhost/link-preview/dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd?v=10';
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation((name: string, args?: unknown) => {
    if (name === 'clipboard_link_preview_get') {
      return Promise.resolve({
        title: 'Nami Repository',
        imageUrl: null,
        finalUrl: 'https://github.com/atheboron/nami',
        imagePending: true,
      });
    }
    return baseInvoke(name, args);
  });

  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
  await mount('clipboard');

  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(calls('clipboard_link_preview_get')).toHaveLength(1));

  // Stage 1: Title and cross-domain Target row appear immediately before Stage 2 image arrives.
  await waitFor(() => expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('Nami Repository'));
  const targetRow = detail.querySelector<HTMLElement>('.clipboard-smart-url [data-meta="final-url"]');
  expect(targetRow).toBeTruthy();
  expect(targetRow?.querySelector('.clipboard-smart-value')?.textContent).toBe('https://github.com/atheboron/nami');
  expect(detail.querySelector('.clipboard-link-preview-stage')).toBeNull();

  // Target row supports one-click copy.
  fireEvent.click(within(targetRow!).getByRole('button', { name: 'Copy Target' }));
  await waitFor(() => expect(calls('clipboard_text_copy')).toHaveLength(1));
  expect(calls('clipboard_text_copy')[0][1]).toEqual({ text: 'https://github.com/atheboron/nami' });

  // Stale Stage 2 update for another record must be strictly ignored.
  await emit('clipboard_link_preview_updated', {
    recordId: 'other-record',
    title: 'Wrong Record',
    imageUrl: 'nami-media://localhost/link-preview/eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee?v=11',
    finalUrl: null,
  });
  expect(detail.querySelector('.clipboard-link-preview-stage')).toBeNull();
  expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('Nami Repository');

  // Matching Stage 2 update renders the cover image without re-invoking IPC.
  await emit('clipboard_link_preview_updated', {
    recordId: 'first',
    title: 'Nami Repository',
    imageUrl: stage2ImageUrl,
    finalUrl: 'https://github.com/atheboron/nami',
  });
  const img = await waitFor(() => {
    const el = detail.querySelector<HTMLImageElement>('.clipboard-link-preview-image');
    expect(el).toBeTruthy();
    return el!;
  });
  expect(img.getAttribute('src')).toBe(stage2ImageUrl);
  expect(calls('clipboard_link_preview_get')).toHaveLength(1);

  // Stale-while-revalidate background refresh updates an already-loaded preview in place without re-invoking IPC.
  const refreshedImageUrl = 'nami-media://localhost/link-preview/ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff?v=20';
  await emit('clipboard_link_preview_updated', {
    recordId: 'first',
    title: 'Nami Repository (Updated)',
    imageUrl: refreshedImageUrl,
    finalUrl: 'https://github.com/atheboron/nami',
  });
  await waitFor(() => expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('Nami Repository (Updated)'));
  await waitFor(() => expect(detail.querySelector<HTMLImageElement>('.clipboard-link-preview-image')?.getAttribute('src')).toBe(refreshedImageUrl));
  expect(calls('clipboard_link_preview_get')).toHaveLength(1);
});

it('merges raw links into one unified URL card with adaptive dividers and preserves local parsing when link previews are disabled', async () => {
  const sampleDate = '2026-12-02T14:20:00Z';
  const trackingUrl = 'https://www.bilibili.com/video/BV1xx411c7mD?vd_source=abc123&spm_id_from=333.1007';
  const plainQueryUrl = 'https://example.test/search?page=2&sort=asc';
  const bareUrl = 'https://example.test/docs';
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    textSubtype: 'link',
    text: trackingUrl,
    characterCount: trackingUrl.length,
    date: sampleDate,
  };
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation((name: string, args?: unknown) => {
    if (name === 'clipboard_link_preview_get') {
      return Promise.resolve({
        title: 'Bilibili Video Title',
        imageUrl: 'nami-media://localhost/link-preview/ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff?v=1',
        finalUrl: 'https://m.bilibili.com/video/BV1xx411c7mD',
      });
    }
    return baseInvoke(name, args);
  });

  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
  await mount('clipboard');

  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('Bilibili Video Title'));

  // Cover preview stays outside above the unified URL card; Link + Target sit in the top URL zone, separated by 1 divider from Title below.
  const content = detail.querySelector('.clipboard-detail-content')!;
  const stage = content.querySelector('.clipboard-link-preview-stage')!;
  const card = content.querySelector('.clipboard-smart-url')!;
  expect(stage).toBeTruthy();
  expect(card.contains(stage)).toBe(false);
  expect(stage.compareDocumentPosition(card) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(content.querySelectorAll('.clipboard-detail-text')).toHaveLength(1);
  expect(card.querySelector('[data-meta="source"] .clipboard-smart-url-source .clipboard-detail-text')?.textContent).toBe(trackingUrl);
  expect(within(card.querySelector<HTMLElement>('[data-meta="source"]')!).getByRole('button', { name: 'Copy Link' })).toBeTruthy();

  // (Link + Target) | (Title) -> exactly 1 divider, zero clean-url row, no query-parameter section.
  expect([...card.querySelectorAll('.clipboard-smart-key')].map((el) => el.textContent)).toEqual(['Link', 'Target', 'Title']);
  expect(card.querySelector('[data-meta="clean-url"]')).toBeNull();
  expect(card.querySelectorAll('.clipboard-smart-divider')).toHaveLength(1);
  expect(card.querySelector('.clipboard-smart-section.clipboard-smart-divider')).toBeTruthy();
  expect(card.querySelector('.clipboard-smart-params')).toBeNull();
  expect(card.querySelector('[data-meta="final-url"]')).toBeTruthy();

  // Localized zh-CN card keys use 链接 / 目标链接 / 标题 when link preview is enabled.
  const zhCard = render(
    <ClipboardUrlCard
      source={trackingUrl}
      sourceText={trackingUrl}
      finalUrl="https://m.bilibili.com/video/BV1xx411c7mD"
      title="Bilibili Video Title"
      canCopy
      onCopy={vi.fn().mockResolvedValue(true)}
      t={translator('zh-CN')}
    />,
  );
  expect([...zhCard.container.querySelectorAll('.clipboard-smart-key')].map((el) => el.textContent)).toEqual(['链接', '目标链接', '标题']);
  zhCard.unmount();

  // Disabling link previews removes the embedded URL card completely and renders raw text directly.
  await emit('clipboard_controls_changed', { ...bridge.snapshot.clipboardControls, linkPreviewEnabled: false });
  await waitFor(() => expect(detail.querySelector('.clipboard-smart-url')).toBeNull());
  expect(detail.querySelector('.clipboard-link-preview-stage')).toBeNull();
  expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe(trackingUrl);

  // Plain query URL without tracking params (previews off) renders raw link directly without URL card.
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    textSubtype: 'link',
    text: plainQueryUrl,
    characterCount: plainQueryUrl.length,
    date: sampleDate,
  };
  await emit('clipboard_changed', 2);
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe(plainQueryUrl));
  expect(detail.querySelector('.clipboard-smart-url')).toBeNull();

  // Bare link with previews off renders raw text directly without URL card.
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    textSubtype: 'link',
    text: bareUrl,
    characterCount: bareUrl.length,
    date: sampleDate,
  };
  await emit('clipboard_changed', 3);
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe(bareUrl));
  expect(detail.querySelector('.clipboard-smart-url')).toBeNull();
});

it('displays unified Email type metadata regardless of email domain', async () => {
  const sampleDate = '2026-12-02T15:30:21Z';

  records = [
    { ...first(), id: 'first', kind: 'text', textSubtype: 'email', text: 'alice@gmail.com', characterCount: 15, date: sampleDate },
    { ...first(), id: 'second', kind: 'text', textSubtype: 'email', text: 'mailto:vip@foxmail.com', characterCount: 22, date: sampleDate },
    { ...first(), id: 'third', kind: 'text', textSubtype: 'email', text: 'support@example.com', characterCount: 19, date: sampleDate },
  ];
  const rendered = direct();
  const typeMeta = () => rendered.container.querySelector('.clipboard-detail-metadata [data-meta="type"] > span:last-child')?.textContent;
  await waitFor(() => expect(typeMeta()).toBe('Text · Email'));

  const rerenderDetail = (clipboardDetailId: string, locale: 'en' | 'zh-CN') => rendered.rerender(
    <ClipboardDetail
      snapshot={{ ...bridge.snapshot, window: { ...bridge.snapshot.window, clipboardDetailId } }}
      native
      t={translator(locale)}
      command={async (name, args) => { await bridge.invoke(name, args); }}
      activity={vi.fn()}
    />,
  );

  rerenderDetail('second', 'en');
  await waitFor(() => expect(typeMeta()).toBe('Text · Email'));

  rerenderDetail('third', 'en');
  await waitFor(() => expect(typeMeta()).toBe('Text · Email'));

  rerenderDetail('first', 'zh-CN');
  await waitFor(() => expect(typeMeta()).toBe('文本 · 邮箱'));

  rerenderDetail('second', 'zh-CN');
  await waitFor(() => expect(typeMeta()).toBe('文本 · 邮箱'));

  rerenderDetail('third', 'zh-CN');
  await waitFor(() => expect(typeMeta()).toBe('文本 · 邮箱'));
});

it('refetches active link preview on clipboard_cache_cleared', async () => {
  const sampleDate = '2026-12-02T16:00:00Z';
  let previewCalls = 0;
  const original = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_link_preview_get') {
      previewCalls += 1;
      return {
        title: `Wiki Title #${previewCalls}`,
        imageUrl: `nami-media://localhost/link-preview/abc?v=${previewCalls}`,
      };
    }
    return original(name, args);
  });

  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    textSubtype: 'link',
    text: 'https://zh.wikipedia.org/wiki/Rust',
    characterCount: 34,
    date: sampleDate,
  };
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
  await mount('clipboard');
  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(previewCalls).toBe(1));
  await waitFor(() => expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('Wiki Title #1'));

  await emit('clipboard_cache_cleared', null);
  await waitFor(() => expect(previewCalls).toBe(2));
  await waitFor(() => expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('Wiki Title #2'));
});

it('enforces the 8 MiB detail session cache budget across large text records', async () => {
  const sampleDate = '2026-12-02T16:00:00Z';
  const bigA = `AAA ${'a'.repeat(3_000_000)}`;
  const bigB = `BBB ${'b'.repeat(3_000_000)}`;
  const template = first();
  records = [
    { ...template, id: 'big-a', kind: 'text', textSubtype: undefined, text: bigA, characterCount: bigA.length, date: sampleDate },
    { ...template, id: 'big-b', kind: 'text', textSubtype: undefined, text: bigB, characterCount: bigB.length, date: sampleDate },
  ];

  const detailCalls: string[] = [];
  let resolveSecondA!: (value: ClipboardDetailData) => void;
  fetchDetail = (id) => {
    detailCalls.push(id);
    if (id === 'big-a' && detailCalls.filter((item) => item === 'big-a').length >= 2) {
      return new Promise((resolve) => { resolveSecondA = resolve; });
    }
    return Promise.resolve(structuredClone(records.find((record) => record.id === id)!));
  };

  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
  bridge.snapshot.window.clipboardDetailId = 'big-a';
  const rendered = render(
    <ClipboardDetail
      snapshot={bridge.snapshot}
      native
      t={translator('en')}
      command={async (name, args) => { await bridge.invoke(name, args); }}
      activity={vi.fn()}
    />,
  );
  const detail = rendered.container.querySelector('section.clipboard-detail')!;
  const rerenderId = (clipboardDetailId: string) => rendered.rerender(
    <ClipboardDetail
      snapshot={{ ...bridge.snapshot, window: { ...bridge.snapshot.window, clipboardDetailId } }}
      native
      t={translator('en')}
      command={async (name, args) => { await bridge.invoke(name, args); }}
      activity={vi.fn()}
    />,
  );

  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent?.startsWith('AAA')).toBe(true));

  // Loading big-b (~6 MiB UTF-16) evicts big-a (~6 MiB UTF-16) because combined size exceeds the 8 MiB cap.
  rerenderId('big-b');
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent?.startsWith('BBB')).toBe(true));

  // Returning to big-a must be a cold load (no warm cache hit), so data-switching stays true until fetch resolves.
  rerenderId('big-a');
  await waitFor(() => expect(detailCalls.filter((id) => id === 'big-a').length).toBe(2));
  expect(detail.getAttribute('data-switching')).toBe('true');

  await act(async () => {
    resolveSecondA(structuredClone(records[0]));
  });
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent?.startsWith('AAA')).toBe(true));
});

it('caps overlong single-paragraph plain text previews at 10 KB without truncating Note edits, smart JSON formatting, or chunked multi-line previews, and strips U+FFFC in list rows', async () => {
  const sampleDate = '2026-12-02T16:30:00Z';
  const longLine = `PREFIX-${'z'.repeat(12_500)}-TAIL`;
  const bigJson = JSON.stringify({ items: Array.from({ length: 400 }, (_, i) => ({ id: i, label: `row-${i}-payload-value` })) });
  const largeMultiLine = Array.from({ length: 260 }, (_, i) => `Section ${i}\tColB\t${'x'.repeat(70)}`).join('\n');

  records = [
    { ...first(), id: 'first', kind: 'text', text: longLine, characterCount: longLine.length, date: sampleDate },
    { ...first(), id: 'big-json', kind: 'text', text: bigJson, characterCount: bigJson.length, date: sampleDate },
    { ...first(), id: 'big-multi', kind: 'text', text: largeMultiLine, characterCount: largeMultiLine.length, date: sampleDate },
    { ...first(), id: 'fffc-row', kind: 'text', text: 'Inline\uFFFC\uFFFC中文', characterCount: 10, date: sampleDate },
  ];

  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
  await mount('clipboard');

  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  // 1) Overlong single-paragraph plain text is capped at 10,000 bytes in detail preview with zero feedback banner.
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent?.length).toBe(10_000));
  expect(detail.querySelector('.record-feedback')).toBeNull();
  expect(detail.querySelector('.clipboard-detail-metadata [data-meta="characters"] > span:last-child')?.textContent).toBe(longLine.length.toLocaleString('en'));

  // Note editor still opens with the full, untruncated original text.
  fireEvent.click(within(detail).getByRole('button', { name: 'Note' }));
  const contentBox = await screen.findByRole<HTMLTextAreaElement>('textbox', { name: 'Content' });
  expect(contentBox.value).toBe(longLine);
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));

  // 2) Single-line 15+ KB JSON defaults to capped raw preview and formats into chunks on Pretty tab.
  await windowState({ clipboardDetailId: 'big-json' });
  await waitFor(() => expect(detail.querySelector<HTMLElement>('.clipboard-detail-text')?.dataset.contentKind).toBe('json'));
  expect(detail.querySelector('.clipboard-detail-toolbar .clipboard-detail-mode')).not.toBeNull();
  expect(detail.querySelector('.clipboard-detail-text')?.textContent?.length).toBe(10_000);
  fireEvent.click(within(detail).getByRole('tab', { name: 'Pretty' }));
  await waitFor(() => expect(detail.querySelectorAll('.clipboard-detail-chunk').length).toBeGreaterThan(1));
  expect(detail.querySelector('.clipboard-detail-text')?.textContent).toContain('"label": "row-399-payload-value"');

  // 3) Large multi-line plain text renders via content-visibility chunks without dropping trailing lines.
  await windowState({ clipboardDetailId: 'big-multi' });
  await waitFor(() => expect(detail.querySelectorAll('.clipboard-detail-chunk').length).toBeGreaterThan(1));
  expect(detail.querySelector('.clipboard-detail-text')?.textContent).toContain('Section 259\tColB');

  // 4) List row strips U+FFFC scalars to prevent CoreText truncation hangs while keeping detail text intact.
  expect(row('fffc-row').textContent).toContain('Inline中文');
  expect(row('fffc-row').textContent).not.toContain('\uFFFC');
});

it('dismisses the scoped detail delete confirm when clicking the scrim backdrop without cancelling on card clicks', async () => {
  records = [{ ...first(), isPinned: true }];
  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(first().text));
  fireEvent.click(within(pane()).getByRole('button', { name: 'Delete' }));

  const dialog = await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
  const layer = dialog.parentElement as HTMLElement;
  expect(layer.classList.contains('clipboard-delete-confirm-layer')).toBe(true);

  // Clicking inside the dialog card or right-clicking the scrim keeps it open.
  fireEvent.pointerDown(dialog, { button: 0 });
  expect(screen.queryByRole('alertdialog')).toBe(dialog);
  fireEvent.pointerDown(layer, { button: 2 });
  expect(screen.queryByRole('alertdialog')).toBe(dialog);

  // Primary click on the scrim backdrop cancels without deleting.
  fireEvent.pointerDown(layer, { button: 0 });
  expect(screen.queryByRole('alertdialog')).toBeNull();
  expect(calls('clipboard_record_update')).toHaveLength(0);
});

it('reserves the intrinsic aspect-ratio box for detail image previews before decode and drops it on load error', async () => {
  records = [{ ...first(), kind: 'image', text: '', width: 1200, height: 600, size: 120_000, files: [] }];
  const previousObserver = globalThis.IntersectionObserver;
  let observerCallback: IntersectionObserverCallback | null = null;
  vi.stubGlobal('IntersectionObserver', class {
    constructor(callback: IntersectionObserverCallback) { observerCallback = callback; }
    observe() {}
    unobserve() {}
    disconnect() {}
  });
  try {
    bridge.snapshot.capabilities.nativeChrome = true;
    bridge.snapshot.window.clipboardVisible = true;
    bridge.snapshot.window.clipboardDetailVisible = true;
    bridge.snapshot.window.clipboardDetailId = 'first';
    bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
    await mount('clipboard');

    const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
    await waitFor(() => expect(detail.querySelector('.clipboard-image-preview .clipboard-media-placeholder')).toBeTruthy());
    const placeholder = detail.querySelector<HTMLElement>('.clipboard-image-preview .clipboard-media-placeholder')!;
    expect(placeholder.style.aspectRatio).toBe('1200 / 600');
    expect(placeholder.style.width).toBe('min(100%, 1200px)');

    // Once intersecting, BOTH the trigger button and <img> reserve the exact intrinsic box while decoding (0 CLS).
    const previewEl = detail.querySelector('.clipboard-image-preview')!;
    act(() => {
      observerCallback?.([{ target: previewEl, isIntersecting: true }] as unknown as IntersectionObserverEntry[], {} as IntersectionObserver);
    });
    const img = await waitFor(() => {
      const node = detail.querySelector<HTMLImageElement>('.clipboard-image-preview img');
      expect(node).toBeTruthy();
      return node!;
    });
    const trigger = img.closest<HTMLButtonElement>('.clipboard-image-trigger')!;
    expect(trigger.dataset.intrinsic).toBe('true');
    expect(trigger.dataset.loading).toBe('true');
    expect(trigger.style.width).toBe('min(100%, 1200px)');
    expect(trigger.style.aspectRatio).toBe('1200 / 600');
    expect(img.getAttribute('width')).toBe('1200');
    expect(img.getAttribute('height')).toBe('600');

    // Decoding clears the loading mask while keeping the intrinsic box stable.
    fireEvent.load(img);
    expect(trigger.dataset.loading).toBeUndefined();
    expect(trigger.style.aspectRatio).toBe('1200 / 600');

    // On decode error, fallback placeholder drops the reserved aspect-ratio box.
    fireEvent.error(img);
    const fallback = await waitFor(() => {
      const node = detail.querySelector<HTMLElement>('.clipboard-image-preview .clipboard-media-placeholder[role="img"]');
      expect(node).toBeTruthy();
      return node!;
    });
    expect(fallback.style.aspectRatio).toBe('');
  } finally {
    vi.stubGlobal('IntersectionObserver', previousObserver);
  }
});

it('keeps loaded detail images visible during maxPixels resize, shows ActivityBeam without intrinsic dimensions, and handles cached complete images', async () => {
  const previousWidth = window.innerWidth;
  const previousScale = window.devicePixelRatio;
  Object.defineProperties(window, {
    innerWidth: { configurable: true, value: 420 },
    devicePixelRatio: { configurable: true, value: 1 },
  });
  try {
    // 1. Without intrinsic dimensions, pending enlargeable image still mounts ActivityBeam until decoded,
    //    and subsequent window resize upgrades src without flashing data-loading back to true.
    const onImageLoad = vi.fn();
    const view = render(
      <ImagePreview
        recordId="resize-no-dims"
        native
        onEnlarge={() => Promise.resolve(true)}
        enlargeLabel="Enlarge"
        onImageLoad={onImageLoad}
      />,
    );
    const img = await waitFor(() => {
      const node = view.container.querySelector<HTMLImageElement>('.clipboard-image-trigger img');
      expect(node).toBeTruthy();
      return node!;
    });
    const trigger = img.closest<HTMLButtonElement>('.clipboard-image-trigger')!;
    expect(trigger.dataset.intrinsic).toBeUndefined();
    expect(trigger.dataset.loading).toBe('true');
    expect(trigger.querySelector('.activity-beam')).toBeTruthy();

    fireEvent.load(img);
    expect(trigger.dataset.loading).toBeUndefined();
    expect(trigger.querySelector('.activity-beam')).toBeNull();
    expect(onImageLoad).toHaveBeenCalledTimes(1);

    Object.defineProperty(window, 'innerWidth', { configurable: true, value: 1100 });
    fireEvent(window, new Event('resize'));
    await waitFor(() => expect(img.getAttribute('src')).toBe('nami-media://localhost/image/resize-no-dims?w=1280'));
    // Already-decoded preview must NOT flash back to loading state on resize.
    expect(trigger.dataset.loading).toBeUndefined();
    expect(trigger.querySelector('.activity-beam')).toBeNull();
    view.unmount();

    // 2. Cache-hit fallback: an already-complete <img> with naturalWidth > 0 clears pending state without firing onLoad.
    const naturalWidthDesc = Object.getOwnPropertyDescriptor(HTMLImageElement.prototype, 'naturalWidth');
    const completeDesc = Object.getOwnPropertyDescriptor(HTMLImageElement.prototype, 'complete');
    Object.defineProperty(HTMLImageElement.prototype, 'complete', { configurable: true, get: () => true });
    Object.defineProperty(HTMLImageElement.prototype, 'naturalWidth', { configurable: true, get: () => 320 });
    try {
      const onCachedLoad = vi.fn();
      const cachedView = render(
        <ImagePreview
          recordId="cached-complete-img"
          native
          onEnlarge={() => Promise.resolve(true)}
          enlargeLabel="Enlarge"
          onImageLoad={onCachedLoad}
        />,
      );
      const cachedTrigger = await waitFor(() => {
        const node = cachedView.container.querySelector<HTMLButtonElement>('.clipboard-image-trigger');
        expect(node).toBeTruthy();
        return node!;
      });
      const cachedImg = cachedTrigger.querySelector<HTMLImageElement>('img')!;
      expect(cachedTrigger.dataset.loading).toBeUndefined();
      expect(cachedTrigger.querySelector('.activity-beam')).toBeNull();
      expect(onCachedLoad).toHaveBeenCalledTimes(1);
      // Subsequent native onLoad for the same URL must not fire onImageLoad twice.
      fireEvent.load(cachedImg);
      expect(onCachedLoad).toHaveBeenCalledTimes(1);

      // 3. Switching recordId while the prior <img> is already complete must never poison warm cache
      //    or invoke onImageLoad with the previous record's URL/bitmap.
      let completeNext = true;
      Object.defineProperty(HTMLImageElement.prototype, 'complete', { configurable: true, get: () => completeNext });
      const onSwitchedLoad = vi.fn();
      const switchView = render(
        <ImagePreview
          recordId="switch-img-a"
          native
          onEnlarge={() => Promise.resolve(true)}
          enlargeLabel="Enlarge"
          onImageLoad={onSwitchedLoad}
        />,
      );
      await waitFor(() => {
        const node = switchView.container.querySelector<HTMLImageElement>('.clipboard-image-trigger img');
        expect(node?.getAttribute('src')).toBe('nami-media://localhost/image/switch-img-a?w=1280');
      });
      expect(onSwitchedLoad).toHaveBeenCalledTimes(1);

      // Before switching to record B, simulate B still decoding (complete = false on new <img>),
      // while A's currently mounted <img> is still complete during render/commit.
      completeNext = false;
      switchView.rerender(
        <ImagePreview
          recordId="switch-img-b"
          native
          onEnlarge={() => Promise.resolve(true)}
          enlargeLabel="Enlarge"
          onImageLoad={onSwitchedLoad}
        />,
      );
      const switchedImg = await waitFor(() => {
        const node = switchView.container.querySelector<HTMLImageElement>('.clipboard-image-trigger img');
        expect(node?.getAttribute('src')).toBe('nami-media://localhost/image/switch-img-b?w=1280');
        return node!;
      });
      // Record B must start pending (not poisoned as loaded with record A's URL) and not fire onImageLoad early.
      expect(switchedImg.closest<HTMLButtonElement>('.clipboard-image-trigger')?.dataset.loading).toBe('true');
      expect(onSwitchedLoad).toHaveBeenCalledTimes(1);
      fireEvent.load(switchedImg);
      expect(switchedImg.closest<HTMLButtonElement>('.clipboard-image-trigger')?.dataset.loading).toBeUndefined();
      expect(onSwitchedLoad).toHaveBeenCalledTimes(2);
      switchView.unmount();
      cachedView.unmount();
    } finally {
      if (naturalWidthDesc) Object.defineProperty(HTMLImageElement.prototype, 'naturalWidth', naturalWidthDesc);
      else delete (HTMLImageElement.prototype as unknown as Record<string, unknown>).naturalWidth;
      if (completeDesc) Object.defineProperty(HTMLImageElement.prototype, 'complete', completeDesc);
      else delete (HTMLImageElement.prototype as unknown as Record<string, unknown>).complete;
    }
  } finally {
    Object.defineProperties(window, {
      innerWidth: { configurable: true, value: previousWidth },
      devicePixelRatio: { configurable: true, value: previousScale },
    });
  }
});

it('gates link preview cover fade-in on image decode, labels the detail scrollbar for details, and swallows scoped delete scrim click-through', async () => {
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    textSubtype: 'link',
    text: 'https://github.com/atheboron/nami',
    isFavorite: true,
    bookmarkId: 'bm-1',
    isPinned: false,
    characterCount: 33,
  };
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation((name: string, args?: unknown) => {
    if (name === 'clipboard_link_preview_get') {
      return Promise.resolve({
        title: 'Nami',
        imageUrl: 'nami-media://localhost/link-preview/dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd?v=5',
      });
    }
    return baseInvoke(name, args);
  });

  const clientHeight = vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(200);
  const scrollHeight = vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(600);
  try {
    bridge.snapshot.window.clipboardVisible = true;
    bridge.snapshot.window.clipboardDetailVisible = true;
    bridge.snapshot.window.clipboardDetailId = 'first';
    bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
    await mount('clipboard');

    const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
    const coverImg = await waitFor(() => {
      const el = detail.querySelector<HTMLImageElement>('.clipboard-link-preview-image');
      expect(el).toBeTruthy();
      return el!;
    });
    // Cover image and stage stay unloaded until decode completes.
    const coverStage = coverImg.parentElement as HTMLElement;
    expect(coverStage.dataset.loaded).toBeUndefined();
    expect(coverImg.dataset.loaded).toBeUndefined();
    fireEvent.load(coverImg);
    expect(coverStage.dataset.loaded).toBe('true');
    expect(coverImg.dataset.loaded).toBe('true');

    // Detail scrollbar uses clipboard details aria-label in both English and Simplified Chinese.
    const scrollbar = within(detail).getByRole('scrollbar');
    expect(scrollbar.getAttribute('aria-label')).toBe('Scroll clipboard preview');
    await emit('locale_changed', 'zh-CN');
    await waitFor(() => expect(scrollbar.getAttribute('aria-label')).toBe('滚动剪贴板预览'));
    await emit('locale_changed', 'en');
    await waitFor(() => expect(scrollbar.getAttribute('aria-label')).toBe('Scroll clipboard preview'));

    // Scoped delete confirm scrim dismisses on pointerdown AND swallows trailing mouseup/click on underlying detail buttons.
    fireEvent.click(within(detail).getByRole('button', { name: 'Pin' }));
    await waitFor(() => expect(within(detail).getByRole('button', { name: 'Unpin' })).toBeTruthy());
    const favoriteBtn = within(detail).getByRole('button', { name: 'Tag', pressed: true });
    fireEvent.click(within(detail).getByRole('button', { name: 'Delete' }));
    const dialog = await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
    const layer = dialog.parentElement as HTMLElement;
    const beforeUpdates = calls('clipboard_record_update').length;
    fireEvent.pointerDown(layer, { button: 0 });
    expect(screen.queryByRole('alertdialog')).toBeNull();
    fireEvent.mouseUp(favoriteBtn, { button: 0 });
    fireEvent.click(favoriteBtn, { button: 0 });
    expect(calls('clipboard_record_update')).toHaveLength(beforeUpdates);
  } finally {
    clientHeight.mockRestore();
    scrollHeight.mockRestore();
  }
});

it('keeps plain-text local image paths as bare text with reveal action only, and degrades unpreviewable single image files to ClipboardFilesCard', async () => {
  const containerImagePath = '/Users/demo/Library/Containers/com.example.chat/Data/Documents/temp/2026-12/synthetic_local_photo.jpg';
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    text: containerImagePath,
    width: null,
    height: null,
    size: null,
    characterCount: containerImagePath.length,
    openTargetKind: 'file',
  };
  records[2] = {
    ...first(),
    id: 'second',
    kind: 'files',
    text: JSON.stringify(['/tmp/broken-or-huge.png']),
    size: 70 * 1024 * 1024,
    width: null,
    height: null,
    characterCount: null,
    files: [{
      path: '/tmp/broken-or-huge.png',
      name: 'broken-or-huge.png',
      exists: true,
      isDir: false,
      isImage: true,
      previewable: false,
      iconDataUrl: null,
    }],
  };

  bridge.snapshot.capabilities.nativeChrome = true;
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
  await mount('clipboard');

  const getContextSpy = vi.spyOn(HTMLCanvasElement.prototype, 'getContext');
  try {
    const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
    await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe(containerImagePath));
    expect(detail.querySelector('.clipboard-image-preview')).toBeNull();
    expect(detail.querySelector('.clipboard-smart-palette')).toBeNull();
    expect(detail.querySelector('.clipboard-smart-text-card')).toBeNull();
    expect(detail.querySelector('.clipboard-detail-metadata [data-meta="size"]')).toBeNull();
    expect(detail.querySelector('.clipboard-detail-metadata [data-meta="type"] > span:last-child')?.textContent).toBe('Text');
    expect(within(detail).getByRole('button', { name: 'Open' })).toBeTruthy();
    expect(getContextSpy).not.toHaveBeenCalled();

    // Single image file marked previewable=false renders ClipboardFilesCard instead of a broken image placeholder.
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'second' });
    await waitFor(() => expect(detail.querySelector('.clipboard-smart-files')).toBeTruthy());
    expect(detail.querySelector('.clipboard-image-preview')).toBeNull();
    expect(detail.textContent).toContain('broken-or-huge.png');
  } finally {
    getContextSpy.mockRestore();
  }
});

it('falls back to ClipboardFilesCard on single image file load error and matches Windows/quoted local paths without UNC', async () => {
  const { mayHaveTextOpenTarget } = await import('../../src/clipboard/openTarget');
  expect(mayHaveTextOpenTarget('"C:\\Users\\Alice\\Pictures\\shot.jpg"')).toBe(true);
  expect(mayHaveTextOpenTarget('~/Pictures/shot.png')).toBe(true);
  expect(mayHaveTextOpenTarget('\\\\?\\C:\\Long\\Path\\img.png')).toBe(true);
  expect(mayHaveTextOpenTarget('\\\\server\\share\\photo.jpg')).toBe(false);

  records[1] = {
    ...first(),
    id: 'first',
    kind: 'files',
    text: JSON.stringify(['/tmp/ephemeral.jpg']),
    size: 4096,
    width: 640,
    height: 480,
    characterCount: null,
    files: [{
      path: '/tmp/ephemeral.jpg',
      name: 'ephemeral.jpg',
      exists: true,
      isDir: false,
      isImage: true,
      previewable: true,
      mtimeMs: 1733221199999,
      iconDataUrl: null,
    }],
  };

  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
  await mount('clipboard');

  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  const img = await waitFor(() => {
    const el = detail.querySelector<HTMLImageElement>('.clipboard-image-preview img');
    expect(el).toBeTruthy();
    return el!;
  });
  expect(img.getAttribute('src')).toContain('&v=1733221199999');
  fireEvent.error(img);
  await waitFor(() => expect(detail.querySelector('.clipboard-image-preview')).toBeNull());
  expect(detail.querySelector('.clipboard-smart-files')).toBeTruthy();
  expect(detail.textContent).toContain('ephemeral.jpg');
});

it('scales small local SVG previews up cleanly on pure glass without frames while preserving original intrinsic size metadata', async () => {
  const { resolveDetailDisplayDimensions } = await import('../../src/clipboard/ClipboardMedia');
  expect(resolveDetailDisplayDimensions(24, 24, true)).toEqual({ width: 128, height: 128 });
  expect(resolveDetailDisplayDimensions(32, 16, true)).toEqual({ width: 128, height: 64 });
  expect(resolveDetailDisplayDimensions(320, 180, true)).toEqual({ width: 320, height: 180 });
  expect(resolveDetailDisplayDimensions(24, 24, false)).toEqual({ width: 24, height: 24 });

  const svgFilePath = '/synthetic/assets/proton.svg';
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'files',
    text: JSON.stringify([svgFilePath]),
    width: 24,
    height: 24,
    size: 1120,
    characterCount: null,
    files: [{
      path: svgFilePath,
      name: 'proton.svg',
      exists: true,
      isDir: false,
      isImage: true,
      previewable: true,
      mtimeMs: 1733221200000,
      iconDataUrl: 'data:image/png;base64,aWNvbg==',
    }],
  };
  records[2] = {
    ...first(),
    id: 'second',
    kind: 'text',
    text: '/synthetic/assets/gmail.svg',
    width: null,
    height: null,
    size: null,
    characterCount: 27,
    openTargetKind: 'file',
  };

  bridge.snapshot.capabilities.nativeChrome = true;
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
  await mount('clipboard');

  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  const trigger = await waitFor(() => {
    const el = detail.querySelector<HTMLButtonElement>('.clipboard-image-trigger');
    expect(el).toBeTruthy();
    return el!;
  });
  expect(trigger.dataset.vector).toBe('true');
  expect(trigger.style.width).toBe('min(100%, 128px)');
  expect(trigger.style.aspectRatio).toBe('24 / 24');
  expect(trigger.querySelector('img')?.getAttribute('data-vector')).toBe('true');
  // Footer retains original intrinsic SVG dimensions, and standard two-row file card renders below preview.
  expect(detail.querySelector('.clipboard-detail-metadata [data-meta="size"] > span:last-child')?.textContent).toBe('24 × 24 · 1.1 KB');
  const fileCard = detail.querySelector<HTMLElement>('.clipboard-smart-file-item')!;
  expect(fileCard).toBeTruthy();
  expect(within(fileCard).getByText('proton.svg')).toBeTruthy();
  expect(within(fileCard).getByText(svgFilePath)).toBeTruthy();

  // Plain-text local SVG path stays plain text with Open action (no inline image preview),
  // and ClipboardFilesCard renders unified Open label and square-arrow-up-right-exit icon.
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'second' });
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('/synthetic/assets/gmail.svg'));
  expect(detail.querySelector('.clipboard-image-trigger')).toBeNull();
  expect(detail.querySelector('.clipboard-detail-metadata [data-meta="size"]')).toBeNull();
  const textOpenBtn = within(detail).getByRole('button', { name: 'Open' });
  expect(textOpenBtn.querySelector('svg.lucide-square-arrow-up-right-exit')).toBeTruthy();

  records[1] = {
    ...records[1],
    files: [
      { path: '/tmp/notes.txt', name: 'notes.txt', exists: true, isDir: false, isImage: false, iconDataUrl: null },
      { path: '/tmp/run.command', name: 'run.command', exists: true, isDir: false, isImage: false, iconDataUrl: null },
    ],
  };
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'first' });
  const openNormalBtn = await within(detail).findByRole('button', { name: 'Open: notes.txt' });
  const openScriptBtn = within(detail).getByRole('button', { name: 'Open: run.command' });
  expect(openNormalBtn.querySelector('svg.lucide-square-arrow-up-right-exit')).toBeTruthy();
  expect(openScriptBtn.querySelector('svg.lucide-square-arrow-up-right-exit')).toBeTruthy();
});

it('previews single text/code files on demand via Eye/Undo2 and exits both file and SVG previews on first Escape', async () => {
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  const htmlPath = '/Users/apple/Desktop/preview.html';
  const mdPath = '/Users/apple/Desktop/notes.md';
  const pdfPath = '/Users/apple/Desktop/report.pdf';
  const htmlContent = '<!doctype html>\n<html lang="zh-CN">\n<title>Nami Preview</title>\n</html>';
  const mdContent = '# Notes\n\nPlain prose paragraph.';
  let failPreview: false | 'missing' | 'denied' = false;

  records[0] = {
    ...first(),
    id: 'first',
    kind: 'files',
    text: JSON.stringify([htmlPath]),
    width: null,
    height: null,
    size: 73,
    characterCount: null,
    files: [{
      path: htmlPath,
      name: 'preview.html',
      exists: true,
      isDir: false,
      isImage: false,
      textPreviewable: true,
      mtimeMs: 1733221200000,
      iconDataUrl: 'data:image/png;base64,aWNvbg==',
    }],
  };
  records[1] = {
    ...records[1],
    id: 'second',
    kind: 'files',
    text: JSON.stringify([mdPath]),
    width: null,
    height: null,
    size: 28,
    characterCount: null,
    files: [{
      path: mdPath,
      name: 'notes.md',
      exists: true,
      isDir: false,
      isImage: false,
      textPreviewable: true,
      mtimeMs: 1733221200000,
      iconDataUrl: 'data:image/png;base64,aWNvbg==',
    }],
  };
  records[2] = {
    ...records[2],
    id: 'third',
    kind: 'files',
    text: JSON.stringify([pdfPath]),
    width: null,
    height: null,
    size: 4096,
    characterCount: null,
    files: [{
      path: pdfPath,
      name: 'report.pdf',
      exists: true,
      isDir: false,
      isImage: false,
      iconDataUrl: 'data:image/png;base64,aWNvbg==',
    }],
  };
  records.push({
    ...first(),
    id: 'svg-inline',
    kind: 'text',
    text: '<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10"/></svg>',
    width: null,
    height: null,
    size: null,
    characterCount: 62,
    files: [],
  });

  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_record_detail') {
      const recordId = (args as { recordId?: string })?.recordId;
      if (recordId === 'second' && failPreview) {
        return {
          ...records[1],
          size: null,
          files: [{
            ...records[1].files[0],
            exists: false,
            accessDenied: failPreview === 'denied',
            textPreviewable: undefined,
          }],
        };
      }
    }
    if (name === 'clipboard_file_text_preview') {
      if (failPreview === 'denied') throw new Error('clipboard_file_denied');
      if (failPreview === 'missing') throw new Error('clipboard_file_missing');
      const recordId = (args as { recordId?: string })?.recordId;
      if (recordId === 'first') return { text: htmlContent, isCode: true, truncated: false };
      if (recordId === 'second') return { text: mdContent, isCode: false, truncated: false };
      throw new Error('clipboard_file_unpreviewable');
    }
    return baseInvoke(name, args);
  });

  const metaLabels = () => [...pane().querySelectorAll('.clipboard-detail-metadata > div > span:first-child')].map((el) => el.textContent);
  const rendered = direct();

  // 1. Default single text file shows ClipboardFilesCard without reading file content eagerly, with File | Content tabs.
  await waitFor(() => expect(within(pane()).getByText('preview.html')).toBeTruthy());
  expect(calls('clipboard_file_text_preview')).toHaveLength(0);
  expect(pane().querySelector('.clipboard-smart-file-item')).toBeTruthy();
  expect(pane().querySelector('.clipboard-detail-text')).toBeNull();
  expect(pane().querySelector('.clipboard-detail-toolbar [data-action="preview"]')).toBeNull();
  expect(metaLabels()).toEqual(['Application', 'Type', 'Size', 'Copied']);
  const fileTab = within(pane()).getByRole('tab', { name: 'File' });
  const contentTab = within(pane()).getByRole('tab', { name: 'Content' });
  expect(fileTab.getAttribute('aria-selected')).toBe('true');
  expect(contentTab.getAttribute('aria-selected')).toBe('false');

  // 2. Clicking Content reads on demand, renders bare monospace code text, and keeps 4 file metadata rows.
  fireEvent.click(contentTab);
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(htmlContent));
  expect(calls('clipboard_file_text_preview')).toHaveLength(1);
  expect(pane().querySelector<HTMLElement>('.clipboard-detail-text')?.dataset.filePreview).toBe('code');
  expect(pane().querySelector('.clipboard-smart-file-item')).toBeNull();
  expect(metaLabels()).toEqual(['Application', 'Type', 'Size', 'Copied']);
  expect(within(pane()).getByRole('tab', { name: 'Content' }).getAttribute('aria-selected')).toBe('true');
  expect(within(pane()).getByRole('tab', { name: 'File' }).getAttribute('aria-selected')).toBe('false');

  // 3. Escape while on Content tab hides clipboard directly (consistent with Image | Text tabs).
  fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
  await waitFor(() => expect(calls('window_hide')).toHaveLength(1));

  // 4. Switching back to File tab and re-opening Content hits session cache (no duplicate IPC).
  fireEvent.click(within(pane()).getByRole('tab', { name: 'File' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-smart-file-item')).toBeTruthy());
  expect(pane().querySelector('.clipboard-detail-text')).toBeNull();
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Content' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(htmlContent));
  expect(calls('clipboard_file_text_preview')).toHaveLength(1);

  // 5. Prose file (.md) renders with data-file-preview="prose"; failure on deleted file stays silent and hides File | Content tabs.
  rendered.rerender(
    <ClipboardDetail
      snapshot={{ ...bridge.snapshot, window: { ...bridge.snapshot.window, clipboardDetailId: 'second' } }}
      native
      t={translator('en')}
      command={async (name, args) => { await bridge.invoke(name, args); }}
      activity={() => {}}
    />,
  );
  await waitFor(() => expect(within(pane()).getByText('notes.md')).toBeTruthy());
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Content' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(mdContent));
  expect(pane().querySelector<HTMLElement>('.clipboard-detail-text')?.dataset.filePreview).toBe('prose');
  fireEvent.click(within(pane()).getByRole('tab', { name: 'File' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-smart-file-item')).toBeTruthy());

  // Simulate cache invalidation + file becoming permission-denied OR disappearing before click (including reloaded detail losing textPreviewable):
  // keeps File | Content tabs mounted so the error state does not vanish on reload.
  await emit('clipboard_changed', 10);
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'Content' })).toBeTruthy());
  failPreview = 'missing';
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Content' }));
  await waitFor(() => expect(within(pane()).getByRole('status').textContent).toBe('File not found'));
  await waitFor(() => expect(calls('clipboard_record_detail').length).toBeGreaterThanOrEqual(4));
  expect(within(pane()).getByRole('tab', { name: 'File' })).toBeTruthy();
  expect(within(pane()).getByRole('tab', { name: 'Content' }).getAttribute('aria-selected')).toBe('true');
  expect(within(pane()).getByRole('status').textContent).toBe('File not found');
  fireEvent.click(within(pane()).getByRole('tab', { name: 'File' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-smart-file-item')).toBeTruthy());

  // Same reload regression check for clipboard_file_denied.
  failPreview = false;
  await emit('clipboard_changed', 11);
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'Content' })).toBeTruthy());
  failPreview = 'denied';
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Content' }));
  await waitFor(() => expect(within(pane()).getByRole('status').textContent).toBe('Permission required to read file content'));
  await act(async () => { await Promise.resolve(); });
  expect(within(pane()).getByRole('status').textContent).toBe('Permission required to read file content');
  fireEvent.click(within(pane()).getByRole('tab', { name: 'File' }));
  await waitFor(() => expect(within(pane()).getByText('Access Denied')).toBeTruthy());
  failPreview = false;

  // 6. Non-text binary file (.pdf) does not show File | Content tabs.
  rendered.rerender(
    <ClipboardDetail
      snapshot={{ ...bridge.snapshot, window: { ...bridge.snapshot.window, clipboardDetailId: 'third' } }}
      native
      t={translator('en')}
      command={async (name, args) => { await bridge.invoke(name, args); }}
      activity={() => {}}
    />,
  );
  await waitFor(() => expect(within(pane()).getByText('report.pdf')).toBeTruthy());
  expect(within(pane()).queryByRole('tab', { name: 'Content' })).toBeNull();

  // 7. Inline SVG Preview tab also hides clipboard directly on Escape (consistent with Image | Text tabs).
  rendered.rerender(
    <ClipboardDetail
      snapshot={{ ...bridge.snapshot, window: { ...bridge.snapshot.window, clipboardDetailId: 'svg-inline' } }}
      native
      t={translator('en')}
      command={async (name, args) => { await bridge.invoke(name, args); }}
      activity={() => {}}
    />,
  );
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toContain('<svg'));
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Preview' }));
  expect(await within(pane()).findByRole('img', { name: 'SVG Preview' })).toBeTruthy();
  const hideCountBeforeSvgEsc = calls('window_hide').length;
  fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
  await waitFor(() => expect(calls('window_hide')).toHaveLength(hideCountBeforeSvgEsc + 1));
});

it('locks single image file overview stage and palette slot height while keeping clipboard images unchanged and debouncing rapid scrubbing', async () => {
  const prevDpr = window.devicePixelRatio;
  Object.defineProperty(window, 'devicePixelRatio', { configurable: true, value: 2 });
  const nowSpy = vi.spyOn(performance, 'now');
  let nowMs = 1000;
  nowSpy.mockImplementation(() => nowMs);

  const makeImageFileRecord = (id: string, name: string, width: number, height: number, mtimeMs: number) => ({
    ...first(),
    id,
    kind: 'files' as const,
    text: JSON.stringify([`/Users/apple/Pictures/${name}`]),
    width,
    height,
    size: 512_000,
    characterCount: null,
    files: [{
      path: `/Users/apple/Pictures/${name}`,
      name,
      exists: true,
      isDir: false,
      isImage: true,
      previewable: true,
      mtimeMs,
      iconDataUrl: null,
    }],
  });

  records = [
    makeImageFileRecord('first', 'wide-banner.jpg', 4000, 1200, 1001),
    makeImageFileRecord('file-tall', 'tall-phone.jpg', 1000, 3600, 1002),
    makeImageFileRecord('file-mid', 'photo-3.jpg', 3200, 2400, 1003),
    makeImageFileRecord('file-final', 'photo-4.jpg', 2400, 1800, 1004),
    {
      ...first(),
      id: 'pure-image',
      kind: 'image',
      text: '',
      width: 1200,
      height: 1800,
      size: 204_800,
      characterCount: null,
      files: [],
    },
  ];

  const data = new Uint8ClampedArray(48 * 48 * 4);
  for (let i = 0; i < 48 * 48; i += 1) {
    data[i * 4] = 56;
    data[i * 4 + 1] = 189;
    data[i * 4 + 2] = 248;
    data[i * 4 + 3] = 255;
  }
  const ctxSpy = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(() => ({
    drawImage: vi.fn(),
    getImageData: vi.fn(() => ({ data })),
  }) as unknown as CanvasRenderingContext2D);

  try {
    bridge.snapshot.capabilities.nativeChrome = true;
    bridge.snapshot.window.clipboardVisible = true;
    bridge.snapshot.window.clipboardDetailVisible = true;
    const rendered = direct();

    // 1. First image file loads immediately (0ms), uses overview stage + h=480 + scope=detail,
    //    and reserves a static 5-slot palette card before image load completes.
    const stage = await waitFor(() => {
      const node = pane().querySelector<HTMLElement>('.clipboard-image-preview[data-overview-stage="true"]');
      expect(node).toBeTruthy();
      return node!;
    });
    const firstImg = await waitFor(() => {
      const node = stage.querySelector<HTMLImageElement>('img');
      expect(node).toBeTruthy();
      return node!;
    });
    expect(firstImg.getAttribute('src')).toMatch(/^nami-media:\/\/localhost\/image\/first\?w=\d+&h=480&v=1001&scope=detail$/);
    const placeholderPalette = pane().querySelector<HTMLElement>('.clipboard-smart-palette[data-placeholder="true"]');
    expect(placeholderPalette).toBeTruthy();
    expect(placeholderPalette?.getAttribute('aria-hidden')).toBe('true');
    expect(placeholderPalette?.querySelectorAll('.clipboard-palette-swatch-placeholder')).toHaveLength(5);
    expect(pane().querySelector('.clipboard-smart-file-item')).toBeTruthy();

    // Once loaded, placeholder transitions in-place to real palette group and warms the URL cache.
    Object.defineProperties(firstImg, {
      naturalWidth: { value: 640, configurable: true },
      naturalHeight: { value: 192, configurable: true },
    });
    fireEvent.load(firstImg);
    await waitFor(() => expect(pane().querySelector('.clipboard-smart-palette[role="group"]')).toBeTruthy());
    expect(pane().querySelector('.clipboard-smart-palette[data-placeholder="true"]')).toBeNull();

    // 2. Rapid scrubbing (<120ms between switches) defers cold image fetches by 70ms so passed-over
    //    records never mount an <img>, while keeping the fixed overview stage + palette placeholder + file card.
    const rerenderId = (recordId: string) => {
      rendered.rerender(
        <ClipboardDetail
          snapshot={{ ...bridge.snapshot, window: { ...bridge.snapshot.window, clipboardDetailId: recordId } }}
          native
          t={translator('en')}
          command={async (name, args) => { await bridge.invoke(name, args); }}
          activity={() => {}}
        />,
      );
    };

    nowMs += 30;
    rerenderId('file-tall');
    await waitFor(() => expect(within(pane()).getByText('tall-phone.jpg')).toBeTruthy());
    expect(pane().querySelector('.clipboard-image-preview[data-overview-stage="true"]')).toBeTruthy();
    expect(pane().querySelector('.clipboard-smart-palette[data-placeholder="true"]')).toBeTruthy();
    expect(pane().querySelector('.clipboard-image-preview img')).toBeNull();

    nowMs += 30;
    rerenderId('file-mid');
    await waitFor(() => expect(within(pane()).getByText('photo-3.jpg')).toBeTruthy());
    expect(pane().querySelector('.clipboard-image-preview img')).toBeNull();

    nowMs += 30;
    rerenderId('file-final');
    await waitFor(() => expect(within(pane()).getByText('photo-4.jpg')).toBeTruthy());
    expect(pane().querySelector('.clipboard-image-preview img')).toBeNull();

    // After pausing >=70ms on the final record, only the resting record fetches its bounded preview.
    const finalImg = await waitFor(() => {
      const node = pane().querySelector<HTMLImageElement>('.clipboard-image-preview img');
      expect(node).toBeTruthy();
      return node!;
    }, { timeout: 1000 });
    expect(finalImg.getAttribute('src')).toMatch(/^nami-media:\/\/localhost\/image\/file-final\?w=\d+&h=480&v=1004&scope=detail$/);

    // 3. Returning rapidly to a warm cached record renders <img> immediately (0ms) with cached palette.
    nowMs += 30;
    rerenderId('first');
    await waitFor(() => expect(within(pane()).getByText('wide-banner.jpg')).toBeTruthy());
    expect(pane().querySelector<HTMLImageElement>('.clipboard-image-preview img')?.getAttribute('src')).toContain('/image/first?');
    expect(pane().querySelector('.clipboard-smart-palette[role="group"]')).toBeTruthy();

    // 4. Pure clipboard images (kind === 'image') keep existing un-clamped layout and omit overview stage / placeholder palette.
    nowMs += 200;
    rerenderId('pure-image');
    const pureImg = await waitFor(() => {
      const node = pane().querySelector<HTMLImageElement>('.clipboard-image-preview img');
      expect(node).toBeTruthy();
      return node!;
    });
    expect(pane().querySelector('.clipboard-image-preview[data-overview-stage="true"]')).toBeNull();
    expect(pane().querySelector('.clipboard-smart-palette[data-placeholder="true"]')).toBeNull();
    expect(pureImg.getAttribute('src')).toMatch(/^nami-media:\/\/localhost\/image\/pure-image\?w=\d+&scope=detail$/);
  } finally {
    ctxSpy.mockRestore();
    nowSpy.mockRestore();
    Object.defineProperty(window, 'devicePixelRatio', { configurable: true, value: prevDpr });
  }
});

it('supports Image/Text tablist arrow/Home/End navigation, keyboard image enlarge, and detail PageUp/PageDown/Home/End scrolling', async () => {
  bridge.snapshot.capabilities.nativeChrome = true;
  const user = (await import('@testing-library/user-event')).default.setup();
  const original = bridge.invoke.getMockImplementation()!;
  let revision = 0;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_image_enlarge') return null;
    return original(name, args);
  });
  records[1] = {
    ...first(),
    kind: 'image',
    text: 'Image',
    width: 800,
    height: 600,
    size: 4096,
    characterCount: null,
    imageIndexStatus: 'indexed',
    ocrText: 'Scrollable OCR line\n'.repeat(40),
  };

  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-image-preview')).not.toBeNull());

  // Default Image tab: no standalone Extract text, Copy, Paste, or Translate buttons; Image/Text tabs shown with Image selected.
  const detail = pane();
  const tablist = within(detail).getByRole('tablist', { name: 'Image view' });
  const imageTab = within(tablist).getByRole('tab', { name: 'Image' });
  const textTab = within(tablist).getByRole('tab', { name: 'Text' });

  // Clicking/mousedown on [role=tab] does not steal focus to detail container.
  const tabDown = new MouseEvent('mousedown', { bubbles: true, cancelable: true });
  textTab.dispatchEvent(tabDown);
  expect(tabDown.defaultPrevented).toBe(false);
  expect(document.activeElement).not.toBe(detail);

  // Image enlarge trigger is Tab-reachable and activates on Enter/Space.
  const enlargeBtn = await waitFor(() => {
    const btn = detail.querySelector<HTMLButtonElement>('.clipboard-image-trigger');
    expect(btn).toBeTruthy();
    return btn!;
  });
  expect(enlargeBtn.tabIndex).toBe(0);
  act(() => enlargeBtn.focus());
  expect(document.activeElement).toBe(enlargeBtn);
  await user.keyboard('{Enter}');
  await waitFor(() => expect(calls('clipboard_image_enlarge')).toHaveLength(1));
  await act(async () => {});
  await user.keyboard(' ');
  await waitFor(() => expect(calls('clipboard_image_enlarge')).toHaveLength(2));

  // Roving tabindex + ArrowRight / ArrowLeft on Image/Text tablist without switching list category; Home/End are blocked.
  act(() => imageTab.focus());
  expect(document.activeElement).toBe(imageTab);
  expect(imageTab.tabIndex).toBe(0);
  expect(textTab.tabIndex).toBe(-1);
  fireEvent.keyDown(imageTab, { key: 'ArrowRight', code: 'ArrowRight' });
  expect(document.activeElement).toBe(textTab);
  expect(textTab.getAttribute('aria-selected')).toBe('true');
  expect(textTab.tabIndex).toBe(0);
  expect(imageTab.tabIndex).toBe(-1);
  expect(document.querySelector<HTMLElement>('.history-filter-trigger')?.dataset.filter).toBe('all');

  const tabHome = new KeyboardEvent('keydown', { key: 'Home', code: 'Home', bubbles: true, cancelable: true });
  textTab.dispatchEvent(tabHome);
  expect(tabHome.defaultPrevented).toBe(true);
  expect(document.activeElement).toBe(textTab);
  expect(textTab.getAttribute('aria-selected')).toBe('true');

  const tabEnd = new KeyboardEvent('keydown', { key: 'End', code: 'End', bubbles: true, cancelable: true });
  textTab.dispatchEvent(tabEnd);
  expect(tabEnd.defaultPrevented).toBe(true);
  expect(document.activeElement).toBe(textTab);

  // Focusing the detail container, tab, or scrollbar lets only PageDown / PageUp (85% height) scroll detail text; Arrow/Home/End are blocked.
  const scroller = detail.querySelector<HTMLElement>('.history-list')!;
  Object.defineProperties(scroller, {
    clientHeight: { value: 120, configurable: true },
    scrollHeight: { value: 720, configurable: true },
  });
  fireEvent.scroll(scroller);

  act(() => textTab.focus());
  fireEvent.keyDown(textTab, { key: 'PageDown', code: 'PageDown' });
  expect(scroller.scrollTop).toBe(102);

  act(() => detail.focus());
  fireEvent.keyDown(detail, { key: 'ArrowDown', code: 'ArrowDown', altKey: true });
  expect(scroller.scrollTop).toBe(204);
  const detailEnd = new KeyboardEvent('keydown', { key: 'End', code: 'End', bubbles: true, cancelable: true });
  detail.dispatchEvent(detailEnd);
  expect(detailEnd.defaultPrevented).toBe(true);
  expect(scroller.scrollTop).toBe(204);
  fireEvent.keyDown(detail, { key: 'ArrowUp', code: 'ArrowUp', altKey: true });
  expect(scroller.scrollTop).toBe(102);
  const detailHome = new KeyboardEvent('keydown', { key: 'Home', code: 'Home', bubbles: true, cancelable: true });
  detail.dispatchEvent(detailHome);
  expect(detailHome.defaultPrevented).toBe(true);
  expect(scroller.scrollTop).toBe(102);

  const detailScrollbar = within(detail).getByRole('scrollbar');
  act(() => detailScrollbar.focus());
  fireEvent.keyDown(detailScrollbar, { key: 'ArrowDown', code: 'ArrowDown' });
  expect(scroller.scrollTop).toBe(102);
  fireEvent.keyDown(detailScrollbar, { key: 'Home', code: 'Home' });
  expect(scroller.scrollTop).toBe(102);
  fireEvent.keyDown(detailScrollbar, { key: 'ArrowUp', code: 'ArrowUp', altKey: true });
  expect(scroller.scrollTop).toBe(0);
  fireEvent.keyDown(detailScrollbar, { key: 'PageDown', code: 'PageDown' });
  expect(scroller.scrollTop).toBe(102);

  // Native forwarded clipboard_detail_action pageDown/pageUp also scroll the detail pane.
  await emit('clipboard_detail_action', 'pageDown');
  expect(scroller.scrollTop).toBe(204);
  await emit('clipboard_detail_action', 'pageUp');
  expect(scroller.scrollTop).toBe(102);

  // Child inside detail HistoryList scrolls exactly once (no double scroll between HistoryList and ClipboardDetail section).
  const detailTextNode = detail.querySelector<HTMLElement>('.clipboard-detail-text')!;
  fireEvent.keyDown(detailTextNode, { key: 'ArrowDown', code: 'ArrowDown', altKey: true });
  expect(scroller.scrollTop).toBe(204);

  // Extra modifiers (AltGr / Ctrl+Alt, Shift+Alt, Meta+Alt, Alt+PageDown, Shift+PageDown) and IME composing are ignored.
  fireEvent.keyDown(detail, { key: 'ArrowDown', code: 'ArrowDown', altKey: true, ctrlKey: true });
  fireEvent.keyDown(detail, { key: 'ArrowDown', code: 'ArrowDown', altKey: true, shiftKey: true });
  fireEvent.keyDown(detail, { key: 'ArrowDown', code: 'ArrowDown', altKey: true, metaKey: true });
  fireEvent.keyDown(detail, { key: 'PageDown', code: 'PageDown', altKey: true });
  fireEvent.keyDown(detail, { key: 'PageDown', code: 'PageDown', shiftKey: true });
  fireEvent.keyDown(detail, { key: 'ArrowDown', code: 'ArrowDown', altKey: true, isComposing: true });
  fireEvent.keyDown(detail, { key: 'ArrowDown', code: 'ArrowDown', altKey: true, keyCode: 229 });
  expect(scroller.scrollTop).toBe(204);

  // Native dual-webview window body focus handles Alt+ArrowUp/Down via handleNativeDetailWindowKey.
  act(() => (document.activeElement as HTMLElement | null)?.blur());
  fireEvent.keyDown(document.body, { key: 'ArrowUp', code: 'ArrowUp', altKey: true });
  expect(scroller.scrollTop).toBe(102);
  fireEvent.keyDown(document.body, { key: 'ArrowDown', code: 'ArrowDown', altKey: true });
  expect(scroller.scrollTop).toBe(204);

  // Opening delete confirm on a pinned record (role="alertdialog" portal) blocks Alt+Arrow / PageDown from scrolling detail behind the dialog.
  fireEvent.click(within(detail).getByRole('button', { name: 'Pin' }));
  await waitFor(() => expect(within(detail).getByRole('button', { name: 'Unpin' })).toBeTruthy());
  fireEvent.click(within(detail).getByRole('button', { name: 'Delete' }));
  const confirmDialog = await screen.findByRole('alertdialog');
  const cancelBtn = within(confirmDialog).getByRole('button', { name: 'Cancel' });
  act(() => cancelBtn.focus());
  fireEvent.keyDown(cancelBtn, { key: 'ArrowUp', code: 'ArrowUp', altKey: true });
  fireEvent.keyDown(cancelBtn, { key: 'PageUp', code: 'PageUp' });
  expect(scroller.scrollTop).toBe(204);
  fireEvent.click(cancelBtn);
});

it('preserves unrelated cached detail entries across external captures while invalidating on unscoped immediate mutations', async () => {
  records = [
    { ...first(), id: 'first', text: 'Record A detail body', openTargetKind: null },
    { ...first(), id: 'second', text: 'Record B detail body', openTargetKind: null },
    { ...first(), id: 'third', text: 'Record C detail body', openTargetKind: null },
  ];
  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Record A detail body'));

  // Cache record B, then switch to record C.
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'second' });
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Record B detail body'));
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'third' });
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Record C detail body'));

  // 1) Targeted clipboard_changed for 'first' while viewing 'third' must not trigger redundant IPC for 'third' or evict 'second'.
  const detailCallsBeforeTargeted = calls('clipboard_record_detail').length;
  await emit('clipboard_changed', { revision: 10, id: 'first' });
  expect(calls('clipboard_record_detail')).toHaveLength(detailCallsBeforeTargeted);

  // 2) Bare numeric clipboard_changed (external copy) while viewing 'third' refreshes 'third' silently without evicting 'second'.
  await emit('clipboard_changed', 11);
  await waitFor(() => expect(calls('clipboard_record_detail').length).toBeGreaterThan(detailCallsBeforeTargeted));

  // Switching back to 'second' hits the warm SWR cache immediately with zero cold-load state.
  let resolveRevalidate: ((value: ClipboardDetailData) => void) | null = null;
  fetchDetail = () => new Promise((resolve) => { resolveRevalidate = resolve; });
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'second' });
  expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Record B detail body');
  expect(pane().hasAttribute('data-switching')).toBe(false);
  expect(pane().getAttribute('aria-busy')).toBe('false');
  await act(async () => { resolveRevalidate?.(structuredClone(records[1])); });
  expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Record B detail body');

  // 3) Unscoped { revision, immediate: true } (e.g., list mutation/cleanup) while viewing 'third' MUST invalidate 'second' so stale data is never served.
  fetchDetail = undefined;
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'third' });
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Record C detail body'));

  records[1].text = 'Record B mutated from list';
  const callsBeforeImmediate = calls('clipboard_record_detail').length;
  await emit('clipboard_changed', { revision: 12, immediate: true });
  await waitFor(() => expect(calls('clipboard_record_detail').length).toBeGreaterThan(callsBeforeImmediate));

  let resolveColdReload: ((value: ClipboardDetailData) => void) | null = null;
  fetchDetail = () => new Promise((resolve) => { resolveColdReload = resolve; });
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'second' });
  expect(pane().getAttribute('data-switching')).toBe('true');
  expect(pane().getAttribute('aria-busy')).toBe('true');
  expect(pane().querySelector('.clipboard-detail-text')).toBeNull();
  await act(async () => { resolveColdReload?.(structuredClone(records[1])); });
  expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Record B mutated from list');
});

it('renders record title in detail metadata with decorative app icon, dims inert clipboard list during scoped delete confirm, and times out stalled stage-2 link previews', async () => {
  records = [{
    ...first(),
    id: 'first',
    title: 'A very long user note title that wraps cleanly inside metadata',
    text: 'https://example.test/article',
    textSubtype: 'link',
    isPinned: true,
    sourceApp: { name: 'Finder', iconDataUrl: 'data:image/png;base64,Zm9v' },
  }];
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation((name: string, args?: unknown) => {
    if (name === 'clipboard_link_preview_get') {
      return Promise.resolve({
        title: 'Example Article',
        imageUrl: null,
        finalUrl: null,
        imagePending: true,
      });
    }
    return baseInvoke(name, args);
  });

  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));

  // Footer omits record title and keeps 4 uniform metadata rows while highlighting the Note action.
  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => {
    const labels = [...detail.querySelectorAll('.clipboard-detail-metadata > div > span:first-child')].map((el) => el.textContent);
    expect(labels).toEqual(['Application', 'Type', 'Characters', 'Copied']);
  });
  expect(detail.querySelector('.clipboard-detail-metadata [data-meta="title"]')).toBeNull();
  expect(within(detail).getByRole('button', { name: 'Note' }).classList.contains('record-noted')).toBe(true);

  // UX-21: RecordHeading inside ClipboardDetail renders the app icon as decorative (no duplicate "Finder, Finder" image role).
  const metaHeading = detail.querySelector('.clipboard-detail-metadata .history-row-heading')!;
  const iconImg = metaHeading.querySelector<HTMLImageElement>('img.history-origin')!;
  expect(iconImg.getAttribute('alt')).toBe('');
  expect(iconImg.getAttribute('aria-hidden')).toBe('true');
  expect(within(metaHeading as HTMLElement).queryByRole('img')).toBeNull();

  // UX-23: Scoped detail delete confirm keeps .clipboard-delete-confirm-layer in .clipboard-detail-slot while dimming inert .clipboard-panel.
  fireEvent.click(within(detail).getByRole('button', { name: 'Delete' }));
  const deleteDialog = await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
  expect(deleteDialog.parentElement?.classList.contains('clipboard-delete-confirm-layer')).toBe(true);
  expect(document.querySelector('.clipboard-detail-slot')?.contains(deleteDialog)).toBe(true);
  const leftPanel = document.querySelector<HTMLElement>('.clipboard-panel')!;
  await waitFor(() => expect(leftPanel.hasAttribute('inert')).toBe(true));
  expect(leftPanel.style.opacity).toBe('');
  const clipboardCss = readFileSync('src/clipboard/clipboard.css', 'utf8');
  expect(clipboardCss).toMatch(/\.clipboard-panel\.history-panel\s*\{[^}]*transition:\s*opacity 140ms ease-out;/);
  expect(clipboardCss).toMatch(/\.clipboard-panel\.history-panel\[inert\]\s*\{\s*opacity:\s*0\.55;\s*\}/);
  fireEvent.click(within(deleteDialog).getByRole('button', { name: 'Cancel' }));
  await waitFor(() => expect(leftPanel.hasAttribute('inert')).toBe(false));

  // The cover may use the full backend deadline before the activity beam clears.
  vi.useFakeTimers();
  try {
    await emit('clipboard_cache_cleared', undefined);
    await act(async () => { await vi.advanceTimersByTimeAsync(200); });
    const detailBeam = detail.querySelector<HTMLElement>(':scope > .activity-beam')!;
    expect(detailBeam.getAttribute('aria-hidden')).toBe('false');
    await act(async () => { await vi.advanceTimersByTimeAsync(350); });
    expect(detailBeam.getAttribute('data-visible')).toBe('true');
    await act(async () => { await vi.advanceTimersByTimeAsync(14_000); });
    expect(detailBeam.getAttribute('aria-hidden')).toBe('false');
    await act(async () => { await vi.advanceTimersByTimeAsync(2_000); });
    expect(detailBeam.getAttribute('aria-hidden')).toBe('true');
    expect(detailBeam.getAttribute('data-visible')).toBe('false');
  } finally {
    vi.useRealTimers();
  }
});

it('opens scoped Add bookmark dialog when 0 groups exist and opens scoped BookmarkPickerDialog with color sync when 2+ groups exist', async () => {
  bridge.snapshot.bookmarkGroups = [];
  await open();
  expect([...pane().querySelectorAll('.clipboard-detail-toolbar [data-action]')].map((el) => (el as HTMLElement).dataset.action)).toEqual(['translate', 'paste', 'copy', 'note', 'favorite', 'pin', 'delete']);

  // 0 groups: clicking detail Bookmark button OR pressing ⌘D in the detail pane opens scoped Add bookmark dialog and creating auto-assigns the record.
  const zeroBtn = within(pane()).getByRole('button', { name: 'Tag' });
  expect(zeroBtn.getAttribute('aria-haspopup')).toBe('dialog');
  expect(zeroBtn.getAttribute('aria-pressed')).toBeNull();
  pane().focus();
  fireEvent.keyDown(pane(), { key: 'd', code: 'KeyD', metaKey: true });
  const shortcutCreateDialog = await screen.findByRole('dialog', { name: 'New Tag' });
  expect(shortcutCreateDialog.closest('.clipboard-detail-slot')).toBeTruthy();
  fireEvent.keyDown(window, { key: 'Escape', code: 'Escape' });
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'New Tag' })).toBeNull());

  fireEvent.click(zeroBtn);
  const createDialog = await screen.findByRole('dialog', { name: 'New Tag' });
  expect(createDialog.closest('.clipboard-detail-slot')).toBeTruthy();
  expect((within(createDialog).getByRole('textbox', { name: 'Name' }) as HTMLInputElement).value).toBe('Tag 1');
  fireEvent.click(within(createDialog).getAllByRole('radio')[0]); // crimson
  await act(async () => {
    fireEvent.click(within(createDialog).getByRole('button', { name: /Create/i }));
  });
  await waitFor(() => expect(calls('bookmark_group_create')).toHaveLength(1));
  await waitFor(() => expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'bookmark', bookmarkIds: ['bm-1'] }));
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'New Tag' })).toBeNull());
  await waitFor(() => {
    const activeAfterCreate = within(pane()).getByRole('button', { name: 'Tag', pressed: true });
    expect(activeAfterCreate.classList.contains('record-favorite')).toBe(true);
    expect(activeAfterCreate.style.getPropertyValue('--action-bookmark-color')).toBe('var(--bookmark-color-crimson)');
  });

  // Add a second bookmark group via live bookmark_groups_changed event: detail button opens scoped BookmarkPickerDialog and syncs gradient color.
  await emit('bookmark_groups_changed', [
    { id: 'bm-1', name: 'Work', color: 'crimson', position: 0, createdAt: 1 },
    { id: 'bm-2', name: 'Read', color: 'azure', position: 1, createdAt: 2 },
  ]);
  const bookmarkBtn = await within(pane()).findByRole('button', { name: 'Tag' });
  expect(bookmarkBtn.getAttribute('aria-haspopup')).toBe('dialog');
  expect(bookmarkBtn.getAttribute('aria-pressed')).toBeNull();
  expect(bookmarkBtn.classList.contains('record-favorite')).toBe(true);
  fireEvent.click(bookmarkBtn);
  const picker = await screen.findByRole('dialog', { name: 'Choose Tags' });
  expect(picker.closest('.clipboard-detail-slot')).toBeTruthy();
  expect(picker.querySelector('.bookmark-dialog-title [data-symbol="bookmark"]')).toBeTruthy();
  const initialActive = picker.querySelectorAll('.bookmark-picker-option[data-active="true"]');
  expect(initialActive).toHaveLength(1);
  expect((initialActive[0] as HTMLElement).dataset.bookmarkId).toBe('bm-1');
  expect(picker.querySelector('[data-bookmark-action="remove"]')).toBeTruthy();

  fireEvent.keyDown(picker, { key: 'ArrowDown', code: 'ArrowDown' });
  fireEvent.keyDown(picker, { key: ' ', code: 'Space' });
  fireEvent.keyDown(picker, { key: 'Enter', code: 'Enter' });
  await waitFor(() => expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'bookmark', bookmarkIds: ['bm-1', 'bm-2'] }));
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Choose Tags' })).toBeNull());
  await waitFor(() => {
    const activeBtn = within(pane()).getByRole('button', { name: 'Tag' });
    expect(activeBtn.getAttribute('aria-haspopup')).toBe('dialog');
    expect(activeBtn.classList.contains('record-favorite')).toBe(true);
    expect(activeBtn.querySelector('svg.bookmark-gradient-icon')).toBeTruthy();
    expect(activeBtn.getAttribute('aria-description')).toBe('Tags: Work, Read');
  });
});

it('pins detail Copy directly left of Note for all record types, supports Command-C without selection, and stays silent on missing files', async () => {
  records = [
    { id: 'first', kind: 'text', title: '', text: 'Hello detail copy', date: '2026-11-16T10:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false, width: null, height: null, size: null, characterCount: 17, files: [] },
    { id: 'img', kind: 'image', title: '', text: '', date: '2026-11-16T09:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false, width: 640, height: 480, size: 12_000, characterCount: null, files: [], imageIndexStatus: 'indexed', ocrText: 'Image OCR line' },
    { id: 'files', kind: 'files', title: '', text: '["/tmp/missing.txt"]', date: '2026-11-16T08:00:00Z', isFavorite: false, bookmarkId: null, isPinned: false, width: null, height: null, size: null, characterCount: null, files: [{ path: '/tmp/missing.txt', name: 'missing.txt', exists: false, isDir: false, isImage: false, iconDataUrl: null }] },
  ];
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_record_copy') {
      const targetId = (args as { recordId?: string })?.recordId;
      return targetId === 'files'
        ? { status: 'failed', copyStatus: 'not_written', code: 'clipboard_file_missing' }
        : { status: 'dispatched', copyStatus: 'current', code: null };
    }
    if (name === 'clipboard_record_use') {
      const targetId = (args as { recordId?: string })?.recordId;
      return targetId === 'files'
        ? { status: 'failed', copyStatus: 'not_written', code: 'clipboard_file_missing' }
        : { status: 'dispatched', copyStatus: 'current', code: null };
    }
    return baseInvoke(name, args);
  });
  await open();

  // Text record: Paste sits directly left of Copy and Copy directly left of Note (non-animated trailing group).
  const actionIds = () => [...pane().querySelectorAll('.clipboard-detail-toolbar [data-action]')].map((el) => (el as HTMLElement).dataset.action);
  expect(actionIds()).toEqual(['translate', 'paste', 'copy', 'note', 'favorite', 'pin', 'delete']);
  expect(pane().querySelector('[data-action="paste"]')?.hasAttribute('data-animated')).toBe(false);
  expect(pane().querySelector('[data-action="copy"]')?.hasAttribute('data-animated')).toBe(false);

  // Clicking toolbar Paste on a normal text record invokes clipboard_record_use(recordId, 'paste') and shows done state.
  const textPasteBtn = within(pane()).getByRole('button', { name: 'Paste' });
  fireEvent.click(textPasteBtn);
  await waitFor(() => expect(calls('clipboard_record_use')).toHaveLength(1));
  expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'paste' });
  await waitFor(() => expect(textPasteBtn.classList.contains('record-copied')).toBe(true));

  // Command-C in detail pane with no selection triggers toolbar Copy and shows done state without hiding window.
  pane().focus();
  expect(fireEvent.keyDown(pane(), { key: 'c', code: 'KeyC', metaKey: true })).toBe(false);
  await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(1));
  expect(calls('clipboard_record_copy').at(-1)?.[1]).toEqual({ recordId: 'first' });
  const copyBtn = within(pane()).getByRole('button', { name: 'Copy' });
  await waitFor(() => expect(copyBtn.classList.contains('record-copied')).toBe(true));
  expect(copyBtn.querySelector('.copy-success')).toBeTruthy();
  expect(calls('window_hide')).toHaveLength(0);

  // Switch to image record: Image tab keeps Paste directly left of Copy; Text tab pastes/copies OCR text (derived copy does not trigger list toast).
  fireEvent.focus(row('img').querySelector('button')!);
  await waitFor(() => expect(within(pane()).getByRole('tablist', { name: 'Image view' })).toBeTruthy());
  expect(actionIds()).toEqual(['paste', 'copy', 'note', 'favorite', 'pin', 'delete']);
  await waitFor(() => expect(within(pane()).getByRole('button', { name: 'Copy' }).classList.contains('record-copied')).toBe(false));
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy' }));
  await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(2));
  expect(calls('clipboard_record_copy').at(-1)?.[1]).toEqual({ recordId: 'img' });
  await waitFor(() => expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('copied'));

  fireEvent.click(within(pane()).getByRole('tab', { name: 'Text' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Image OCR line'));
  expect(actionIds()).toEqual(['translate', 'paste', 'copy', 'note', 'favorite', 'pin', 'delete']);
  fireEvent.keyDown(pane(), { key: 'c', code: 'KeyC', metaKey: true });
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'Image OCR line', sourceRecordId: 'img' }));
  expect(calls('clipboard_record_copy')).toHaveLength(2);

  // Switch to missing-file record: Paste stays silent without green checkmark; Copy fails without green checkmark and reports File not found toast in the list header.
  fireEvent.focus(row('files').querySelector('button')!);
  await waitFor(() => expect(within(pane()).getByText('missing.txt')).toBeTruthy());
  expect(actionIds()).toEqual(['paste', 'copy', 'note', 'favorite', 'pin', 'delete']);
  const filePasteBtn = within(pane()).getByRole('button', { name: 'Paste' });
  fireEvent.click(filePasteBtn);
  await waitFor(() => expect(calls('clipboard_record_use')).toHaveLength(2));
  expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'files', action: 'paste' });
  expect(filePasteBtn.classList.contains('record-copied')).toBe(false);
  const fileCopyBtn = within(pane()).getByRole('button', { name: 'Copy' });
  fireEvent.click(fileCopyBtn);
  await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(3));
  expect(calls('clipboard_record_copy').at(-1)?.[1]).toEqual({ recordId: 'files' });
  expect(fileCopyBtn.classList.contains('record-copied')).toBe(false);
  await waitFor(() => {
    const toast = document.querySelector('.clipboard-feedback-toast');
    expect(toast?.getAttribute('data-feedback-kind')).toBe('copyFileMissing');
    expect(toast?.getAttribute('data-tone')).toBe('error');
    expect(toast?.textContent).toContain('File not found');
  });
  expect(calls('window_hide')).toHaveLength(0);

  // Switch back to text record: macOS DOM copy event in detail triggers Copy when unselected.
  fireEvent.focus(row('first').querySelector('button')!);
  await waitFor(() => expect(actionIds()).toEqual(['translate', 'paste', 'copy', 'note', 'favorite', 'pin', 'delete']));
  pane().focus();
  const detailCopyEvent = new Event('copy', { bubbles: true, cancelable: true });
  expect(pane().dispatchEvent(detailCopyEvent)).toBe(false);
  await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(4));
  const detailCopyBtn = within(pane()).getByRole('button', { name: 'Copy' });
  await waitFor(() => expect(detailCopyBtn.classList.contains('record-copied')).toBe(true));

  // List Cmd+C shows the feedback toast in the list header without lighting up the detail Copy button twice.
  fireEvent.focus(row('img').querySelector('button')!);
  await waitFor(() => expect(actionIds()).toEqual(['paste', 'copy', 'note', 'favorite', 'pin', 'delete']));
  const imgCopyBtn = within(pane()).getByRole('button', { name: 'Copy' });
  expect(imgCopyBtn.classList.contains('record-copied')).toBe(false);
  fireEvent.keyDown(row('img').querySelector('button')!, { key: 'c', code: 'KeyC', metaKey: true });
  await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(5));
  await waitFor(() => expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('copied'));
  expect(imgCopyBtn.classList.contains('record-copied')).toBe(false);
});

it('confirms deletion only for pinned records in ClipboardDetail', async () => {
  // 1) Regular unmarked record deletes immediately without confirmation.
  const view = direct();
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(first().text));
  fireEvent.click(within(pane()).getByRole('button', { name: 'Delete' }));
  expect(screen.queryByRole('alertdialog')).toBeNull();
  await waitFor(() => expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'delete' }));

  // 2) Tagged-only (unpinned) record also deletes immediately without confirmation.
  records = [
    { id: 'tagged-only', kind: 'text', title: '', text: 'Tagged only', date: '2026-11-16T10:00:00Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: false, width: null, height: null, size: null, characterCount: 11, files: [] },
  ];
  bridge.snapshot.window.clipboardDetailId = 'tagged-only';
  view.rerender(<ClipboardDetail snapshot={structuredClone(bridge.snapshot)} native t={translator('en')} command={async (name, args) => { await bridge.invoke(name, args); }} activity={vi.fn()} />);
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Tagged only'));
  fireEvent.click(within(pane()).getByRole('button', { name: 'Delete' }));
  expect(screen.queryByRole('alertdialog')).toBeNull();
  await waitFor(() => expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'tagged-only', action: 'delete' }));

  // 3) Pinned record requires confirmation before deletion.
  records = [
    { id: 'pinned-bm', kind: 'text', title: '', text: 'Protected', date: '2026-11-16T10:00:00Z', isFavorite: true, bookmarkId: 'bm-1', isPinned: true, width: null, height: null, size: null, characterCount: 9, files: [] },
  ];
  bridge.snapshot.window.clipboardDetailId = 'pinned-bm';
  view.rerender(<ClipboardDetail snapshot={structuredClone(bridge.snapshot)} native t={translator('en')} command={async (name, args) => { await bridge.invoke(name, args); }} activity={vi.fn()} />);
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Protected'));
  fireEvent.click(within(pane()).getByRole('button', { name: 'Delete' }));
  const pinnedDialog = await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
  expect(pinnedDialog.textContent).toContain('This record is pinned and tagged, and cannot be recovered once deleted.');
  fireEvent.click(within(pinnedDialog).getByRole('button', { name: 'Cancel' }));
  await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
  expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'tagged-only', action: 'delete' });

  fireEvent.click(within(pane()).getByRole('button', { name: 'Delete' }));
  const confirmPinned = await screen.findByRole('alertdialog', { name: 'Delete This Record?' });
  fireEvent.click(within(confirmPinned).getByRole('button', { name: 'Delete' }));
  await waitFor(() => expect(calls('clipboard_record_update').at(-1)?.[1]).toEqual({ recordId: 'pinned-bm', action: 'delete' }));
});

it('forwards quick-paste digits 1..9 (top 9 pinned-first items) and respects shortcut precedence from ClipboardDetail', async () => {
  records = [
    { id: 'pinned-item', kind: 'text', title: '', text: 'Pinned item', date: '2026-11-16T12:00:00Z', isFavorite: false, bookmarkId: null, isPinned: true, width: null, height: null, size: null, characterCount: 11, files: [] },
    ...Array.from({ length: 10 }, (_, i) => ({
      id: i === 0 ? 'first' : `ord-${i + 1}`,
      kind: 'text' as const,
      title: '',
      text: `Ordinary ${i + 1}`,
      date: `2026-11-16T10:${String(20 - i).padStart(2, '0')}:00Z`,
      isFavorite: false,
      bookmarkId: null,
      isPinned: false,
      width: null,
      height: null,
      size: null,
      characterCount: 10,
      files: [],
    })),
  ];
  bridge.snapshot.clipboardControls.promoteOnPaste = false;
  await open();
  await waitFor(() => expect(row('ord-10')).toBeTruthy());
  const detail = pane();
  act(() => detail.focus());

  // Cmd+1 forwards and pastes slot 1 (pinned-item); Cmd+9 forwards and pastes slot 9 (ord-8); Cmd+0 is ignored.
  expect(fireEvent.keyDown(detail, { key: '1', code: 'Digit1', metaKey: true })).toBe(false);
  await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'pinned-item', action: 'paste' }));
  expect(fireEvent.keyDown(detail, { key: '9', code: 'Digit9', metaKey: true })).toBe(false);
  await waitFor(() => expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'ord-8', action: 'paste' }));
  const usesAfter9 = calls('clipboard_record_use').length;
  expect(fireEvent.keyDown(detail, { key: '0', code: 'Digit0', metaKey: true })).toBe(true);
  expect(calls('clipboard_record_use')).toHaveLength(usesAfter9);

  // User-bound Cmd+2 for favorite takes precedence over slot 2 in detail pane.
  await emit('clipboard_controls_changed', {
    ...bridge.snapshot.clipboardControls,
    shortcuts: {
      ...bridge.snapshot.clipboardControls.shortcuts,
      favorite: { enabled: true, binding: { code: 'Digit2', modifiers: ['meta'] } },
    },
  });
  const updatesBefore2 = calls('clipboard_record_update').length;
  expect(fireEvent.keyDown(detail, { key: '2', code: 'Digit2', metaKey: true })).toBe(false);
  await waitFor(() => expect(calls('clipboard_record_update')).toHaveLength(updatesBefore2 + 1));
  expect(calls('clipboard_record_use')).toHaveLength(usesAfter9);

  // Retired pinned Cmd+B no longer triggers quick paste.
  expect(fireEvent.keyDown(detail, { key: 'b', code: 'KeyB', metaKey: true })).toBe(true);
  expect(calls('clipboard_record_use')).toHaveLength(usesAfter9);
});

it('renders invisible whitespace markers only in detail plain-text view without altering textContent or selection copy', async () => {
  const sampleText = '  alpha beta  \n\tgamma  delta\r\n';
  records[1] = {
    ...first(),
    text: sampleText,
    characterCount: sampleText.length,
  };

  // Default off: no invisible character markers rendered.
  await open();
  const detailText = () => pane().querySelector<HTMLElement>('.clipboard-detail-text')!;
  expect(detailText().textContent).toBe(sampleText);
  expect(detailText().querySelectorAll('.clipboard-invis-space, .clipboard-invis-tab, .clipboard-invis-newline')).toHaveLength(0);

  // Enable showInvisibleCharacters via live control event: renders markers only in detail plain-text view.
  await emit('clipboard_controls_changed', {
    ...bridge.snapshot.clipboardControls,
    showInvisibleCharacters: true,
  });

  await waitFor(() => expect(detailText().querySelectorAll('.clipboard-invis-space')).toHaveLength(5));
  expect(detailText().querySelectorAll('.clipboard-invis-tab')).toHaveLength(1);
  expect(detailText().querySelectorAll('.clipboard-invis-newline')).toHaveLength(2);
  expect(Array.from(detailText().querySelectorAll<HTMLElement>('.clipboard-invis-space')).every((el) => el.dataset.invis === '·')).toBe(true);
  expect(detailText().querySelector<HTMLElement>('.clipboard-invis-tab')?.dataset.invis).toBe('⇥');

  // List row remains completely clean without invisible markers.
  expect(row('first').querySelectorAll('.clipboard-invis-space, .clipboard-invis-tab, .clipboard-invis-newline')).toHaveLength(0);

  // textContent and selection.toString() stay identical to originalText (no ·, ⇥, or ↵ leaked).
  expect(detailText().textContent).toBe(sampleText);
  const selection = document.getSelection()!;
  const range = document.createRange();
  range.selectNodeContents(detailText());
  selection.removeAllRanges();
  selection.addRange(range);
  try {
    expect(selection.toString()).toBe(sampleText);
  } finally {
    selection.removeAllRanges();
  }

  // Rich link, email, and color detail views remain unaffected.
  records[1] = { ...first(), text: 'https://example.com/path?a=1', characterCount: 28 };
  await emit('clipboard_changed', 101);
  await waitFor(() => expect(detailText().dataset.contentKind).toBe('link'));
  expect(detailText().querySelectorAll('.clipboard-invis-space, .clipboard-invis-tab, .clipboard-invis-newline')).toHaveLength(0);

  records[1] = { ...first(), text: 'user@example.com', characterCount: 16 };
  await emit('clipboard_changed', 102);
  await waitFor(() => expect(detailText().dataset.contentKind).toBe('email'));
  expect(detailText().querySelectorAll('.clipboard-invis-space, .clipboard-invis-tab, .clipboard-invis-newline')).toHaveLength(0);

  records[1] = { ...first(), text: '  #0ea5e9  ', characterCount: 11 };
  await emit('clipboard_changed', 103);
  await waitFor(() => expect(detailText().dataset.contentKind).toBe('color'));
  expect(detailText().querySelectorAll('.clipboard-invis-space, .clipboard-invis-tab, .clipboard-invis-newline')).toHaveLength(0);

  // OCR image text preview and filePreviewMode remain unaffected.
  records[1] = {
    ...first(),
    kind: 'image',
    text: '',
    ocrText: '  OCR  line\t1\n',
    imageIndexStatus: 'indexed',
    characterCount: null,
  };
  await emit('clipboard_changed', 104);
  fireEvent.click(await within(pane()).findByRole('tab', { name: 'Text' }));
  await waitFor(() => expect(detailText().textContent).toBe('  OCR  line\t1\n'));
  expect(detailText().querySelectorAll('.clipboard-invis-space, .clipboard-invis-tab, .clipboard-invis-newline')).toHaveLength(0);

  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_file_text_preview') {
      return { text: '  file  line\t1\n', isCode: true, truncated: false };
    }
    return baseInvoke(name, args);
  });
  records[1] = {
    ...first(),
    kind: 'files',
    text: JSON.stringify(['/tmp/sample.ts']),
    files: [{ path: '/tmp/sample.ts', name: 'sample.ts', exists: true, isDir: false, isImage: false, textPreviewable: true, iconDataUrl: null }],
    imageIndexStatus: undefined,
    ocrText: undefined,
  };
  await emit('clipboard_changed', 105);
  fireEvent.click(await within(pane()).findByRole('tab', { name: 'Content' }));
  await waitFor(() => expect(detailText().dataset.filePreview).toBe('code'));
  expect(detailText().textContent).toBe('  file  line\t1\n');
  expect(detailText().querySelectorAll('.clipboard-invis-space, .clipboard-invis-tab, .clipboard-invis-newline')).toHaveLength(0);

  // Large chunked plain-text detail renders markers inside every chunk including chunk-boundary newline.
  const largeLines = Array.from({ length: 100 }, (_, i) => `  Line ${i}: ${'x'.repeat(170)}`);
  const largeText = largeLines.join('\n');
  records[1] = {
    ...first(),
    kind: 'text',
    text: largeText,
    files: [],
    characterCount: largeText.length,
  };
  await emit('clipboard_changed', 106);
  await waitFor(() => expect(detailText().querySelectorAll('.clipboard-detail-chunk').length).toBeGreaterThan(1));
  const chunks = Array.from(detailText().querySelectorAll<HTMLElement>('.clipboard-detail-chunk'));
  expect(chunks[0].querySelectorAll('.clipboard-invis-space')).toHaveLength(80 * 2);
  expect(chunks[0].querySelectorAll('.clipboard-invis-newline')).toHaveLength(80);
  expect(chunks[1].querySelectorAll('.clipboard-invis-space')).toHaveLength(20 * 2);
  expect(chunks[1].querySelectorAll('.clipboard-invis-newline')).toHaveLength(19);

  // Enforces the 4,000 invisible-marker DOM budget across unchunked and chunked detail text.
  const bodyInvisText = `${' '.repeat(4_500)}body-tail`;
  records[1] = {
    ...first(),
    kind: 'text',
    text: bodyInvisText,
    files: [],
    characterCount: bodyInvisText.length,
  };
  await emit('clipboard_changed', 107);
  await waitFor(() => expect(detailText().textContent).toBe(bodyInvisText));
  expect(detailText().querySelectorAll('.clipboard-detail-chunk')).toHaveLength(0);
  expect(detailText().querySelectorAll('.clipboard-invis-space, .clipboard-invis-tab, .clipboard-invis-newline')).toHaveLength(4_000);

  const hugeLines = Array.from({ length: 240 }, (_, i) => `${' '.repeat(30)}Line ${i}: ${'x'.repeat(70)}`);
  const hugeInvisText = hugeLines.join('\n');
  records[1] = {
    ...first(),
    kind: 'text',
    text: hugeInvisText,
    files: [],
    characterCount: hugeInvisText.length,
  };
  await emit('clipboard_changed', 108);
  await waitFor(() => expect(detailText().querySelectorAll('.clipboard-detail-chunk').length).toBeGreaterThan(2));
  const hugeChunks = Array.from(detailText().querySelectorAll<HTMLElement>('.clipboard-detail-chunk'));
  expect(detailText().querySelectorAll('.clipboard-invis-space, .clipboard-invis-tab, .clipboard-invis-newline')).toHaveLength(4_000);
  expect(hugeChunks[hugeChunks.length - 1].querySelectorAll('.clipboard-invis-space, .clipboard-invis-tab, .clipboard-invis-newline')).toHaveLength(0);
});

it('paginates large file lists incrementally, preserves total count and open-target availability, and supports retry', async () => {
  const totalCount = 130;
  const pageSize = 80;
  const allEntries = Array.from({ length: totalCount }, (_, i) => ({
    path: `/tmp/nami-batch/file-${String(i).padStart(4, '0')}.txt`,
    name: `file-${String(i).padStart(4, '0')}.txt`,
    // First page entries all missing; later entries exist so top Open stays available via hasExistingFile.
    exists: i >= pageSize,
    isDir: false,
    isImage: false,
    iconDataUrl: null,
  }));
  records[1] = {
    ...first(),
    kind: 'files',
    text: JSON.stringify(allEntries.map((entry) => entry.path)),
    characterCount: null,
    files: allEntries.slice(0, pageSize),
    filesTotalCount: totalCount,
    hasExistingFile: true,
  };

  let failNextPage = true;
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_record_files_page') {
      const { offset, limit } = args as { recordId: string; offset: number; limit?: number };
      if (failNextPage) {
        failNextPage = false;
        throw new Error('storage_worker');
      }
      const slice = allEntries.slice(offset, offset + (limit ?? pageSize));
      return {
        entries: slice,
        totalCount,
        hasMore: offset + slice.length < totalCount,
      };
    }
    return baseInvoke(name, args);
  });

  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
  await waitFor(() => expect(pane().querySelectorAll('.clipboard-smart-file-item')).toHaveLength(pageSize));
  // Metadata shows true total count (130), not just loaded page length (80).
  expect(pane().querySelector('.clipboard-detail-metadata [data-meta="count"] > span:last-child')?.textContent).toBe('130');
  // Top toolbar Open stays available because backend reported hasExistingFile: true.
  expect(within(pane()).getByRole('button', { name: 'Open' })).toBeTruthy();

  const loadMoreBtn = pane().querySelector<HTMLButtonElement>('[data-action="load-more-files"]')!;
  expect(loadMoreBtn.textContent).toContain('80 / 130');

  // First page request fails -> switches button to Retry.
  fireEvent.click(loadMoreBtn);
  await waitFor(() => expect(pane().querySelector<HTMLButtonElement>('[data-action="load-more-files"]')?.textContent).toBe('Retry'));
  expect(pane().querySelectorAll('.clipboard-smart-file-item')).toHaveLength(pageSize);

  // Retry succeeds -> appends remaining 50 entries, chunks list via content-visibility, removes Load more button.
  fireEvent.click(pane().querySelector<HTMLButtonElement>('[data-action="load-more-files"]')!);
  await waitFor(() => expect(pane().querySelectorAll('.clipboard-smart-file-item')).toHaveLength(totalCount));
  expect(pane().querySelector('[data-action="load-more-files"]')).toBeNull();
  expect(pane().querySelectorAll('.clipboard-smart-files-chunk').length).toBeGreaterThanOrEqual(2);

  // Opening an item from the second page passes its exact 0-based index (81).
  const openButtons = pane().querySelectorAll<HTMLButtonElement>('[data-action="open-file"]');
  expect(openButtons[0].disabled).toBe(true);
  expect(openButtons[81].disabled).toBe(false);
  fireEvent.click(openButtons[81]);
  await waitFor(() => expect(calls('clipboard_open_target').at(-1)?.[1]).toEqual({ recordId: 'first', fileIndex: 81, execute: true }));
});

it('cycles all top-left detail view tabs with Tab (and cross-webview event) while forwarding Shift+Tab to open the filter menu', async () => {
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_image') return 'data:image/png;base64,iVBORw0KGgo=';
    if (name === 'clipboard_image_text_extract') return 'OCR Hello';
    if (name === 'clipboard_file_text_preview') return { text: 'console.log(1);', isCode: true, truncated: false };
    if (name === 'clipboard_detail_view_cycle') return true;
    if (name === 'clipboard_key_forward') return null;
    if (name === 'clipboard_translation_take') return { recordId: 'first', text: 'Hello world' };
    if (name === 'translation_run') {
      const req = args as { requestId: string; target?: string };
      return {
        requestId: req.requestId,
        engine: 'google',
        detectedSource: 'en',
        translated: req.target === 'ja' ? 'こんにちは' : '你好世界',
      };
    }
    return baseInvoke(name, args);
  });

  // 1) Image record: Tab toggles Image <-> Text via clipboard_detail_view_cycle event.
  records[1] = {
    ...first(),
    kind: 'image',
    text: '',
    ocrText: 'OCR Hello',
    files: [],
    imageIndexStatus: 'indexed',
  };
  const rendered = direct();
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'Image' }).getAttribute('aria-selected')).toBe('true'));
  await emit('clipboard_detail_view_cycle', null);
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'Text' }).getAttribute('aria-selected')).toBe('true'));
  await emit('clipboard_detail_view_cycle', null);
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'Image' }).getAttribute('aria-selected')).toBe('true'));

  // 2) Inline SVG text: Tab toggles Raw <-> Preview.
  records[1] = {
    ...first(),
    kind: 'text',
    text: '<svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="6"/></svg>',
    files: [],
    ocrText: undefined,
    imageIndexStatus: undefined,
  };
  await emit('clipboard_changed', 201);
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'Raw' }).getAttribute('aria-selected')).toBe('true'));
  await emit('clipboard_detail_view_cycle', null);
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'Preview' }).getAttribute('aria-selected')).toBe('true'));
  expect(await within(pane()).findByRole('img', { name: 'SVG Preview' })).toBeTruthy();
  await emit('clipboard_detail_view_cycle', null);
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'Raw' }).getAttribute('aria-selected')).toBe('true'));

  // 3) Single text file: Tab toggles File <-> Content.
  records[1] = {
    ...first(),
    kind: 'files',
    text: JSON.stringify(['/tmp/demo.ts']),
    files: [{ path: '/tmp/demo.ts', name: 'demo.ts', exists: true, isDir: false, isImage: false, textPreviewable: true, iconDataUrl: null }],
  };
  await emit('clipboard_changed', 202);
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'File' }).getAttribute('aria-selected')).toBe('true'));
  await emit('clipboard_detail_view_cycle', null);
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'Content' }).getAttribute('aria-selected')).toBe('true'));
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('console.log(1);'));
  await emit('clipboard_detail_view_cycle', null);
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'File' }).getAttribute('aria-selected')).toBe('true'));

  // 4) Translate view: Tab cycles Primary -> Secondary -> Source -> Primary.
  rendered.rerender(
    <ClipboardDetail
      snapshot={{
        ...bridge.snapshot,
        window: {
          ...bridge.snapshot.window,
          clipboardVisible: true,
          clipboardDetailVisible: true,
          clipboardDetailTranslate: true,
          clipboardDetailId: 'first',
        },
      }}
      native
      t={translator('en')}
      command={async (name, args) => { await bridge.invoke(name, args); }}
      activity={() => {}}
    />,
  );
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'Primary' }).getAttribute('aria-selected')).toBe('true'));
  await emit('clipboard_detail_view_cycle', null);
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'Secondary' }).getAttribute('aria-selected')).toBe('true'));
  await emit('clipboard_detail_view_cycle', null);
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'Source' }).getAttribute('aria-selected')).toBe('true'));
  await emit('clipboard_detail_view_cycle', null);
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'Primary' }).getAttribute('aria-selected')).toBe('true'));

  // 5) Right-pane keyboard bridge: Tab cycles locally without forwarding, while Shift+Tab forwards to open filter menu.
  rendered.unmount();
  bridge.snapshot.capabilities.nativeHistory = true;
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailTranslate = false;
  bridge.snapshot.window.clipboardDetailId = 'first';
  records[1] = {
    ...first(),
    kind: 'text',
    text: '<svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="6"/></svg>',
    files: [],
  };
  await mount('clipboard-detail');
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'Raw' }).getAttribute('aria-selected')).toBe('true'));
  const forwardsBeforeTab = calls('clipboard_key_forward').length;
  fireEvent.keyDown(pane(), { key: 'Tab', code: 'Tab' });
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'Preview' }).getAttribute('aria-selected')).toBe('true'));
  expect(calls('clipboard_key_forward')).toHaveLength(forwardsBeforeTab);
  fireEvent.keyDown(pane(), { key: 'Tab', code: 'Tab', shiftKey: true });
  await waitFor(() => expect(calls('clipboard_key_forward')).toHaveLength(forwardsBeforeTab + 1));
  expect(calls('clipboard_key_forward').at(-1)?.[1]).toEqual({
    event: expect.objectContaining({
      eventType: 'keydown',
      key: 'Tab',
      code: 'Tab',
      shiftKey: true,
      focusClipboard: true,
    }),
  });
});

it('follows active Tab strictly regardless of left/right focus across OCR, File Content, Image Data Preview, and Translate views', async () => {
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  let fileCopyOutcome: unknown = { status: 'dispatched', copyStatus: 'current', code: null };
  let filePasteOutcome: unknown = { status: 'dispatched', copyStatus: 'current', code: null };
  let dataImageCopyOutcome: unknown = { status: 'dispatched', copyStatus: 'current', code: null };
  let dataImagePasteOutcome: unknown = { status: 'dispatched', copyStatus: 'current', code: null };
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_text_copy') return null;
    if (name === 'clipboard_text_paste') return { status: 'dispatched', copyStatus: 'current', code: null };
    if (name === 'clipboard_file_text_preview') return { text: 'const x = 1;', isCode: true, truncated: true };
    if (name === 'clipboard_file_text_copy') return fileCopyOutcome;
    if (name === 'clipboard_file_text_paste') return filePasteOutcome;
    if (name === 'clipboard_data_image_copy') return dataImageCopyOutcome;
    if (name === 'clipboard_data_image_paste') return dataImagePasteOutcome;
    return baseInvoke(name, args);
  });

  records[1] = {
    ...first(),
    id: 'first',
    kind: 'image',
    text: '',
    width: 640,
    height: 480,
    size: 12_000,
    characterCount: null,
    imageIndexStatus: 'indexed',
    ocrText: 'Banner OCR text',
    files: [],
  };

  const rendered = await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-image-preview')).not.toBeNull());

  // 1) Image -> Text (OCR): Tab from LEFT list, then ⌘C and Enter from LEFT list operate on OCR text (never original image).
  const firstRowBtn = row('first').querySelector<HTMLButtonElement>('.history-row-select')!;
  act(() => firstRowBtn.focus());
  fireEvent.keyDown(firstRowBtn, { key: 'Tab', code: 'Tab' });
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Banner OCR text'));

  const recordCopiesBefore = calls('clipboard_record_copy').length;
  const recordUsesBefore = calls('clipboard_record_use').length;
  fireEvent.keyDown(firstRowBtn, { key: 'c', code: 'KeyC', metaKey: true });
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'Banner OCR text', sourceRecordId: 'first' }));
  expect(calls('clipboard_record_copy')).toHaveLength(recordCopiesBefore);
  await waitFor(() => expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('copiedOcr'));

  fireEvent.keyDown(firstRowBtn, { key: 'Enter', code: 'Enter' });
  await waitFor(() => expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Banner OCR text', sourceRecordId: 'first' }));
  expect(calls('clipboard_record_use')).toHaveLength(recordUsesBefore);

  // Empty OCR image on Text tab: left-list ⌘C / Enter emit clear error toast and never fall back to original image.
  records[1] = { ...records[1], imageIndexStatus: 'empty', ocrText: undefined };
  await emit('clipboard_changed', 401);
  expect(await within(pane()).findByText('No text recognized in this image')).toBeTruthy();
  const usesBeforeEmpty = calls('clipboard_record_use').length;
  const copiesBeforeEmpty = calls('clipboard_record_copy').length;
  fireEvent.keyDown(firstRowBtn, { key: 'c', code: 'KeyC', metaKey: true });
  await waitFor(() => expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('copyNoText'));
  fireEvent.keyDown(firstRowBtn, { key: 'Enter', code: 'Enter' });
  await waitFor(() => expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('pasteNoText'));
  expect(calls('clipboard_record_copy')).toHaveLength(copiesBeforeEmpty);
  expect(calls('clipboard_record_use')).toHaveLength(usesBeforeEmpty);

  // 2) Single text file -> Content: shows 64 KB truncation notice, and left-list ⌘C / Enter use full-file backend commands.
  records[2] = {
    ...records[2],
    id: 'second',
    kind: 'files',
    text: JSON.stringify(['/tmp/large.ts']),
    files: [{ path: '/tmp/large.ts', name: 'large.ts', exists: true, isDir: false, isImage: false, textPreviewable: true, iconDataUrl: null }],
  };
  await emit('clipboard_changed', 402);
  const secondRowBtn = row('second').querySelector<HTMLButtonElement>('.history-row-select')!;
  act(() => secondRowBtn.focus());
  await waitFor(() => expect(bridge.snapshot.window.clipboardDetailId).toBe('second'));
  await within(pane()).findByRole('tab', { name: 'Content' });
  fireEvent.keyDown(secondRowBtn, { key: 'Tab', code: 'Tab' });
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('const x = 1;'));
  expect(within(pane()).getByText('Showing first 64 KB · Copy or paste uses full file content')).toBeTruthy();

  fireEvent.keyDown(secondRowBtn, { key: 'c', code: 'KeyC', metaKey: true });
  await waitFor(() => expect(calls('clipboard_file_text_copy').at(-1)?.[1]).toEqual({ recordId: 'second' }));
  await waitFor(() => expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('copiedFileContent'));

  fireEvent.keyDown(secondRowBtn, { key: 'Enter', code: 'Enter' });
  await waitFor(() => expect(calls('clipboard_file_text_paste').at(-1)?.[1]).toEqual({ recordId: 'second' }));

  // Tab back to File -> ⌘C returns to original file record copy.
  fireEvent.keyDown(secondRowBtn, { key: 'Tab', code: 'Tab' });
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'File' }).getAttribute('aria-selected')).toBe('true'));
  const copiesBeforeFileTab = calls('clipboard_record_copy').length;
  fireEvent.keyDown(secondRowBtn, { key: 'c', code: 'KeyC', metaKey: true });
  await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(copiesBeforeFileTab + 1));
  expect(calls('clipboard_record_copy').at(-1)?.[1]).toEqual({ recordId: 'second' });

  // Oversized file error surfaces copyFileTooLarge toast cleanly.
  fileCopyOutcome = { status: 'failed', copyStatus: 'not_written', code: 'clipboard_file_too_large' };
  fireEvent.keyDown(secondRowBtn, { key: 'Tab', code: 'Tab' });
  await waitFor(() => expect(within(pane()).getByRole('tab', { name: 'Content' }).getAttribute('aria-selected')).toBe('true'));
  fireEvent.keyDown(secondRowBtn, { key: 'c', code: 'KeyC', metaKey: true });
  await waitFor(() => expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('copyFileTooLarge'));

  // 3) Image Data URI -> Preview: left-list ⌘C / Enter copy/paste decoded PNG bytes; image load error disables and shows previewUnavailable.
  const pngBase64 = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO7Z0ioAAAAASUVORK5CYII=';
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    text: `data:image/png;base64,${pngBase64}`,
    files: [],
  };
  await emit('clipboard_changed', { revision: 403, id: 'first' });
  act(() => firstRowBtn.focus());
  await waitFor(() => expect(bridge.snapshot.window.clipboardDetailId).toBe('first'));
  await within(pane()).findByRole('tab', { name: 'Preview' });
  fireEvent.keyDown(firstRowBtn, { key: 'Tab', code: 'Tab' });
  const previewImg = await within(pane()).findByRole('img', { name: 'PNG Preview' });

  fireEvent.keyDown(firstRowBtn, { key: 'c', code: 'KeyC', metaKey: true });
  await waitFor(() => expect(calls('clipboard_data_image_copy').at(-1)?.[1]).toEqual({ imageBase64: pngBase64 }));
  await waitFor(() => expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('copiedPreviewImage'));

  fireEvent.keyDown(firstRowBtn, { key: 'Enter', code: 'Enter' });
  await waitFor(() => expect(calls('clipboard_data_image_paste').at(-1)?.[1]).toEqual({ imageBase64: pngBase64, sourceRecordId: 'first' }));

  // Load error on Preview tab: hides Copy/Paste and reports previewUnavailable without falling back to raw text.
  fireEvent.error(previewImg);
  await waitFor(() => expect(within(pane()).getByText('Unable to preview this image data')).toBeTruthy());
  expect(within(pane()).queryByRole('button', { name: 'Copy' })).toBeNull();
  const copiesBeforeBrokenPreview = calls('clipboard_record_copy').length;
  fireEvent.keyDown(firstRowBtn, { key: 'c', code: 'KeyC', metaKey: true });
  await waitFor(() => expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('previewUnavailable'));
  expect(calls('clipboard_record_copy')).toHaveLength(copiesBeforeBrokenPreview);

  // 4) Dual-webview (macOS nativeHistory): syncs clipboard_detail_derived_set and executes delegated clipboard_detail_action locally.
  rendered.unmount();
  bridge.snapshot.capabilities.nativeHistory = true;
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailTranslate = false;
  bridge.snapshot.window.clipboardDetailDerived = false;
  bridge.snapshot.window.clipboardDetailId = 'first';
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'image',
    text: '',
    width: 640,
    height: 480,
    size: 12_000,
    characterCount: null,
    imageIndexStatus: 'indexed',
    ocrText: 'Dual OCR',
    files: [],
  };
  await mount('clipboard-detail');
  await waitFor(() => expect(pane().querySelector('.clipboard-image-preview')).not.toBeNull());
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Text' }));
  await waitFor(() => expect(calls('clipboard_detail_derived_set').at(-1)?.[1]).toEqual({ active: true }));
  await emit('clipboard_detail_action', 'paste');
  await waitFor(() => expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: 'Dual OCR', sourceRecordId: 'first' }));
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Image' }));
  await waitFor(() => expect(calls('clipboard_detail_derived_set').at(-1)?.[1]).toEqual({ active: false }));
});

it('provides row-level copy buttons across Color, Timestamp, DateTime, Cron, and Number cards', async () => {
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_text_copy') return null;
    return baseInvoke(name, args);
  });

  // 1) Color card: HEX / RGB / HSL
  first().text = '#0ea5e9';
  direct();
  expect(await within(pane()).findByText('rgb(14, 165, 233)')).toBeTruthy();
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy RGB' }));
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'rgb(14, 165, 233)' }));
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy HSL' }));
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'hsl(199, 89%, 48%)' }));

  // 2) Timestamp card: Local / ISO copyable, Relative not copyable
  first().text = '1700000000';
  await emit('clipboard_changed', 11);
  expect(await within(pane()).findByText('2023-11-14T22:13:20.000Z')).toBeTruthy();
  expect(within(pane()).queryByRole('button', { name: 'Copy Relative' })).toBeNull();
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy ISO' }));
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: '2023-11-14T22:13:20.000Z' }));

  // 3) DateTime card: Local / Unix (s) / Unix (ms) copyable, Relative not copyable
  first().text = '2023-11-14T22:13:20Z';
  await emit('clipboard_changed', 12);
  expect(await within(pane()).findByText('1700000000000')).toBeTruthy();
  expect(within(pane()).queryByRole('button', { name: 'Copy Relative' })).toBeNull();
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy Unix (ms)' }));
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: '1700000000000' }));

  // 4) Cron card: Schedule copies description, Next 1 copies clean timestamp without relative suffix
  first().text = '*/15 9-18 * * 1-5';
  await emit('clipboard_changed', 13);
  expect(await within(pane()).findByText('Every 15 minutes, 09:00–18:59, Mon–Fri')).toBeTruthy();
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy Schedule' }));
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'Every 15 minutes, 09:00–18:59, Mon–Fri' }));
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy Next 1' }));
  await waitFor(() => {
    const payload = calls('clipboard_text_copy').at(-1)?.[1] as { text?: string } | undefined;
    expect(payload?.text).toMatch(/^\d{4}-\d{2}-\d{2} \d{2}:\d{2}$/);
  });

  // 5) Number card: DEC / HEX / BIN / OCT / Permissions copyable
  first().text = '0o755';
  await emit('clipboard_changed', 15);
  expect(await within(pane()).findByText('rwxr-xr-x')).toBeTruthy();
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy Permissions' }));
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'rwxr-xr-x' }));
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy HEX' }));
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: '0x1ED' }));
});

it('cycles JSON Raw | Pretty | Minified via Tab and copies/pastes active JSON view across left/right focus and dual-webview', async () => {
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_text_copy') return null;
    if (name === 'clipboard_text_paste') return { status: 'dispatched', copyStatus: 'current', code: null };
    return baseInvoke(name, args);
  });

  const rawJson = '{\n  "b": 2,   "a": [1, 2]\n}';
  const prettyJson = '{\n  "b": 2,\n  "a": [\n    1,\n    2\n  ]\n}';
  const minifiedJson = '{"b":2,"a":[1,2]}';
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    text: rawJson,
    characterCount: rawJson.length,
    files: [],
  };

  const rendered = await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(rawJson));
  expect(within(pane()).getByRole('tab', { name: 'Raw' }).getAttribute('aria-selected')).toBe('true');

  // On Raw tab, left-list ⌘C / Enter operate on the original record.
  const firstRowBtn = row('first').querySelector<HTMLButtonElement>('.history-row-select')!;
  act(() => firstRowBtn.focus());
  const rawCopiesBefore = calls('clipboard_record_copy').length;
  const rawUsesBefore = calls('clipboard_record_use').length;
  fireEvent.keyDown(firstRowBtn, { key: 'c', code: 'KeyC', metaKey: true });
  await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(rawCopiesBefore + 1));
  expect(calls('clipboard_record_copy').at(-1)?.[1]).toEqual({ recordId: 'first' });
  fireEvent.keyDown(firstRowBtn, { key: 'Enter', code: 'Enter' });
  await waitFor(() => expect(calls('clipboard_record_use')).toHaveLength(rawUsesBefore + 1));
  expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'activate' });

  // Tab -> Pretty: left-list ⌘C / Enter copy/paste formatted JSON without touching original record commands.
  fireEvent.keyDown(firstRowBtn, { key: 'Tab', code: 'Tab' });
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(prettyJson));
  expect(within(pane()).getByRole('tab', { name: 'Pretty' }).getAttribute('aria-selected')).toBe('true');

  const copiesBeforePretty = calls('clipboard_record_copy').length;
  const usesBeforePretty = calls('clipboard_record_use').length;
  fireEvent.keyDown(firstRowBtn, { key: 'c', code: 'KeyC', metaKey: true });
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: prettyJson, sourceRecordId: 'first' }));
  expect(calls('clipboard_record_copy')).toHaveLength(copiesBeforePretty);
  await waitFor(() => expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('copiedJsonPretty'));

  fireEvent.keyDown(firstRowBtn, { key: 'Enter', code: 'Enter' });
  await waitFor(() => expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: prettyJson, sourceRecordId: 'first' }));
  expect(calls('clipboard_record_use')).toHaveLength(usesBeforePretty);

  // Tab -> Minified: right-pane focus ⌘C / Enter copy/paste minified JSON.
  act(() => pane().focus());
  fireEvent.keyDown(pane(), { key: 'Tab', code: 'Tab' });
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(minifiedJson));
  expect(within(pane()).getByRole('tab', { name: 'Minified' }).getAttribute('aria-selected')).toBe('true');

  fireEvent.keyDown(pane(), { key: 'c', code: 'KeyC', metaKey: true });
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: minifiedJson, sourceRecordId: 'first' }));
  await waitFor(() => expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('copiedJsonMinified'));

  fireEvent.keyDown(pane(), { key: 'Enter', code: 'Enter' });
  await waitFor(() => expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: minifiedJson, sourceRecordId: 'first' }));

  // Tab -> wraps back to Raw.
  fireEvent.keyDown(pane(), { key: 'Tab', code: 'Tab' });
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(rawJson));
  expect(within(pane()).getByRole('tab', { name: 'Raw' }).getAttribute('aria-selected')).toBe('true');

  // Dual-webview (macOS nativeHistory): syncs clipboard_detail_derived_set and executes delegated clipboard_detail_action.
  rendered.unmount();
  bridge.snapshot.capabilities.nativeHistory = true;
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailTranslate = false;
  bridge.snapshot.window.clipboardDetailDerived = false;
  bridge.snapshot.window.clipboardDetailId = 'first';
  await mount('clipboard-detail');
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(rawJson));
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Minified' }));
  await waitFor(() => expect(calls('clipboard_detail_derived_set').at(-1)?.[1]).toEqual({ active: true }));
  await emit('clipboard_detail_action', 'copy');
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: minifiedJson, sourceRecordId: 'first' }));
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Raw' }));
  await waitFor(() => expect(calls('clipboard_detail_derived_set').at(-1)?.[1]).toEqual({ active: false }));
});

it('renders ID timestamp cards and CIDR subnet cards with row-level copy while keeping Color clean and plain IPv4 cardless', async () => {
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_text_copy') return null;
    return baseInvoke(name, args);
  });

  // 1) Color card stays clean (swatch + HEX/RGB/HSL only, no WCAG contrast rows).
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    text: '#0ea5e9',
    textSubtype: 'color',
    files: [],
  };
  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));
  await waitFor(() => expect(pane().querySelector('.clipboard-smart-color')).toBeTruthy());
  expect(pane().querySelector('[data-wcag-row]')).toBeNull();
  expect(within(pane().querySelector<HTMLElement>('.clipboard-detail-content')!).getAllByRole('button', { name: /^Copy\b/ }).map((b) => b.getAttribute('aria-label')))
    .toEqual(['Copy HEX', 'Copy RGB', 'Copy HSL']);

  // 2) UUID v7 card: shows version, embedded timestamp, Compact format, and copies cleanly without top tabs.
  first().text = '017f22e2-79b0-7cc3-98c4-dc0c0c07398f';
  first().textSubtype = undefined;
  await emit('clipboard_changed', 2);
  expect(await within(pane()).findByText('UUID v7')).toBeTruthy();
  expect(pane().querySelector('.clipboard-detail-mode')).toBeNull();
  expect(within(pane()).getByText('2022-02-22T19:22:22.000Z')).toBeTruthy();
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy ISO' }));
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: '2022-02-22T19:22:22.000Z' }));
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy Compact' }));
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: '017f22e279b07cc398c4dc0c0c07398f' }));

  // 3) ULID card: shows embedded timestamp and UUID equivalent copy button.
  first().text = '01ARZ3NDEKTSV4RRFFQ69G5FAV';
  await emit('clipboard_changed', 3);
  expect(await within(pane()).findByText('ULID')).toBeTruthy();
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy UUID' }));
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: '01563e3a-b5d3-d676-4c61-efb99302bd5b' }));

  // 4) ObjectId card: wrapped ObjectId("...") exposes Unix (s) and Hex copy buttons.
  first().text = 'ObjectId("507f1f77bcf86cd799439011")';
  await emit('clipboard_changed', 4);
  expect(await within(pane()).findByText('ObjectId')).toBeTruthy();
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy HEX' }));
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: '507f1f77bcf86cd799439011' }));

  // 5) CIDR card: shows subnet rows and copies Network & Host Range.
  first().text = '192.168.1.42/24';
  await emit('clipboard_changed', 5);
  expect(await within(pane()).findByText('Private (RFC 1918)')).toBeTruthy();
  expect(within(pane()).getByText('255.255.255.0')).toBeTruthy();
  expect(within(pane()).getByText('254')).toBeTruthy();
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy Host Range' }));
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: '192.168.1.1 - 192.168.1.254' }));

  // 6) Plain IPv4 shows scope, integer representation, and Mapped IPv6; bare IPv6 shows Mapped IPv4; IPv6 CIDR shows compressed range.
  first().text = '127.0.0.1';
  await emit('clipboard_changed', 6);
  expect(await within(pane()).findByText('Loopback')).toBeTruthy();
  expect(within(pane()).getByText('2130706433')).toBeTruthy();
  expect(within(pane()).getByText('Mapped IPv6')).toBeTruthy();
  expect(within(pane()).getByText('::ffff:127.0.0.1')).toBeTruthy();

  first().text = '::ffff:192.168.1.1';
  await emit('clipboard_changed', 7);
  expect(await within(pane()).findByText('Private (RFC 1918)')).toBeTruthy();
  expect(within(pane()).getByText('Mapped IPv4')).toBeTruthy();
  expect(within(pane()).getByText('192.168.1.1')).toBeTruthy();

  first().text = '2001:db8::1/120';
  await emit('clipboard_changed', 8);
  expect(await within(pane()).findByText('Documentation')).toBeTruthy();
  expect(within(pane()).getByText('2001:db8::/120')).toBeTruthy();
  expect(within(pane()).getByText('256')).toBeTruthy();
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy Host Range' }));
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: '2001:db8:: - 2001:db8::ff' }));

  // 7) 6-field Cron renders schedule + second-precision next run times.
  first().text = '*/10 * * * * *';
  await emit('clipboard_changed', 9);
  expect(await within(pane()).findByText('Every 10 seconds')).toBeTruthy();
  expect(pane().querySelector('.clipboard-smart-cron .clipboard-smart-section .clipboard-smart-value')?.textContent).toMatch(/^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}$/);

  // 8) XML Raw | Pretty | Minified tabs reuse the formatter toggle and emit XML feedback kinds.
  first().text = '<root><item id="1">ok</item></root>';
  await emit('clipboard_changed', 11);
  await waitFor(() => expect(within(pane()).getByRole('tablist', { name: 'XML view' })).toBeTruthy());
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Pretty' }));
  const prettyXml = '<root>\n  <item id="1">ok</item>\n</root>';
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(prettyXml));
  const detailCopyCalls = calls('clipboard_text_copy').length;
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy' }));
  await waitFor(() => expect(calls('clipboard_text_copy')).toHaveLength(detailCopyCalls + 1));
  expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: prettyXml, sourceRecordId: 'first' });
  await waitFor(() => expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('copiedXmlPretty'));
});

it('cycles Markdown Raw | Preview via Tab, renders safe GFM without remote img loads, and copies/pastes clean plain text', async () => {
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_text_copy') return null;
    if (name === 'clipboard_text_paste') return { status: 'dispatched', copyStatus: 'current', code: null };
    if (name === 'clipboard_open_url') return null;
    return baseInvoke(name, args);
  });

  const md = [
    '## Summary',
    '',
    'Use **Nami** and [Docs](https://example.test/docs).',
    '',
    '- [x] Fast',
    '- [ ] Slow',
    '',
    '| Key | Value |',
    '| --- | --- |',
    '| Mode | Preview |',
    '',
    '![Tracker](https://evil.test/pixel.png)',
  ].join('\n');
  const expectedPlain = [
    'Summary',
    'Use Nami and Docs.',
    '[x] Fast\n[ ] Slow',
    'Key\tValue\nMode\tPreview',
    'Tracker',
  ].join('\n\n');

  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    text: md,
    characterCount: md.length,
    files: [],
  };

  const rendered = await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));

  // Defaults to Raw tab.
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(md));
  expect(within(pane()).getByRole('tab', { name: 'Raw' }).getAttribute('aria-selected')).toBe('true');
  expect(within(pane()).getByRole('tab', { name: 'Preview' }).getAttribute('aria-selected')).toBe('false');
  expect(pane().querySelector('.clipboard-markdown-preview')).toBeNull();

  // Tab from left list switches to safe Markdown preview (no remote <img> rendered, links open via clipboard_open_url).
  const firstRowBtn = row('first').querySelector<HTMLButtonElement>('.history-row-select')!;
  act(() => firstRowBtn.focus());
  fireEvent.keyDown(firstRowBtn, { key: 'Tab', code: 'Tab' });
  await waitFor(() => expect(pane().querySelector('.clipboard-markdown-preview')).toBeTruthy());
  expect(within(pane()).getByRole('tab', { name: 'Preview' }).getAttribute('aria-selected')).toBe('true');
  expect(pane().querySelector('.clipboard-markdown-preview img')).toBeNull();
  expect(pane().querySelector('.clipboard-md-table')).toBeTruthy();
  expect(pane().querySelector('[data-meta="characters"] span:last-child')?.textContent).toBe(String(expectedPlain.length));

  const link = within(pane()).getByRole('link', { name: 'Docs' });
  expect(link.getAttribute('draggable')).toBe('false');
  const auxClickEvent = new MouseEvent('auxclick', { bubbles: true, cancelable: true, button: 1 });
  expect(link.dispatchEvent(auxClickEvent)).toBe(false);
  expect(auxClickEvent.defaultPrevented).toBe(true);
  const dragStartEvent = new Event('dragstart', { bubbles: true, cancelable: true });
  expect(link.dispatchEvent(dragStartEvent)).toBe(false);
  expect(dragStartEvent.defaultPrevented).toBe(true);

  fireEvent.click(link);
  await waitFor(() => expect(calls('clipboard_open_url').at(-1)?.[1]).toEqual({ url: 'https://example.test/docs' }));

  // In Preview tab, ⌘C and Enter copy/paste stripped plain text with copiedPlainText feedback.
  const rawCopiesBefore = calls('clipboard_record_copy').length;
  const rawUsesBefore = calls('clipboard_record_use').length;
  fireEvent.keyDown(firstRowBtn, { key: 'c', code: 'KeyC', metaKey: true });
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: expectedPlain, sourceRecordId: 'first' }));
  expect(calls('clipboard_record_copy')).toHaveLength(rawCopiesBefore);
  await waitFor(() => expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('copiedPlainText'));

  fireEvent.keyDown(firstRowBtn, { key: 'Enter', code: 'Enter' });
  await waitFor(() => expect(calls('clipboard_text_paste').at(-1)?.[1]).toEqual({ text: expectedPlain, sourceRecordId: 'first' }));
  expect(calls('clipboard_record_use')).toHaveLength(rawUsesBefore);

  // Dual-webview (macOS nativeHistory): syncs clipboard_detail_derived_set and executes delegated copy.
  rendered.unmount();
  bridge.snapshot.capabilities.nativeHistory = true;
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailTranslate = false;
  bridge.snapshot.window.clipboardDetailDerived = false;
  bridge.snapshot.window.clipboardDetailId = 'first';
  await mount('clipboard-detail');
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(md));
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Preview' }));
  await waitFor(() => expect(calls('clipboard_detail_derived_set').at(-1)?.[1]).toEqual({ active: true }));
  await emit('clipboard_detail_action', 'copy');
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: expectedPlain, sourceRecordId: 'first' }));
  fireEvent.click(within(pane()).getByRole('tab', { name: 'Raw' }));
  await waitFor(() => expect(calls('clipboard_detail_derived_set').at(-1)?.[1]).toEqual({ active: false }));
});

it('cycles TSV Raw | Table via Tab, renders clean selectable table without tooltips or click-to-copy, and keeps ⌘C/Enter intact', async () => {
  const tsv = [
    'Name\tLocation\tNote',
    'Alice\tSan Francisco, CA\t"VIP ""Gold"""',
    'Bob\tTokyo\t',
  ].join('\n');

  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    text: tsv,
    characterCount: tsv.length,
    files: [],
  };

  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));

  // Defaults to Raw tab.
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(tsv));
  expect(within(pane()).getByRole('tab', { name: 'Raw' }).getAttribute('aria-selected')).toBe('true');
  expect(within(pane()).getByRole('tab', { name: 'Table' }).getAttribute('aria-selected')).toBe('false');
  expect(pane().querySelector('.clipboard-table-preview')).toBeNull();

  // Tab switches to pure selectable Table view (no meta bar, no native title tooltips, no cell buttons).
  const firstRowBtn = row('first').querySelector<HTMLButtonElement>('.history-row-select')!;
  act(() => firstRowBtn.focus());
  fireEvent.keyDown(firstRowBtn, { key: 'Tab', code: 'Tab' });
  await waitFor(() => expect(pane().querySelector('.clipboard-table-preview')).toBeTruthy());
  expect(within(pane()).getByRole('tab', { name: 'Table' }).getAttribute('aria-selected')).toBe('true');
  expect(pane().querySelector('.clipboard-table-meta')).toBeNull();
  expect(pane().querySelector('.clipboard-table-preview button')).toBeNull();
  expect(pane().querySelector('.clipboard-table-preview [title]')).toBeNull();
  expect(pane().querySelectorAll('.clipboard-table thead th')).toHaveLength(3);
  expect(pane().querySelectorAll('.clipboard-table tbody tr')).toHaveLength(2);
  expect(pane().querySelector('.clipboard-table-cell-empty')?.textContent).toBe('—');

  // Clicking a cell is purely non-destructive (does not overwrite clipboard).
  const quotedCell = within(pane()).getByText('VIP "Gold"');
  const textCopiesBefore = calls('clipboard_text_copy').length;
  fireEvent.click(quotedCell);
  expect(calls('clipboard_text_copy')).toHaveLength(textCopiesBefore);

  // Whole-record ⌘C and Enter while on Table tab still copy/paste the original record intact.
  const recordCopiesBefore = calls('clipboard_record_copy').length;
  const recordUsesBefore = calls('clipboard_record_use').length;
  fireEvent.keyDown(firstRowBtn, { key: 'c', code: 'KeyC', metaKey: true });
  await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(recordCopiesBefore + 1));
  expect(calls('clipboard_record_copy').at(-1)?.[1]).toEqual({ recordId: 'first' });

  fireEvent.keyDown(firstRowBtn, { key: 'Enter', code: 'Enter' });
  await waitFor(() => expect(calls('clipboard_record_use')).toHaveLength(recordUsesBefore + 1));
  expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'activate' });

  // Data-only TSV renders without thead when first row contains data values.
  const dataOnlyTsv = '101\tAlice\talice@example.com\t2026-12-13\n102\tBob\tbob@example.com\t2026-12-14';
  first().text = dataOnlyTsv;
  await emit('clipboard_changed', 2);
  await waitFor(() => expect(pane().querySelector('.clipboard-table thead')).toBeNull());
  expect(pane().querySelectorAll('.clipboard-table tbody td')).toHaveLength(8);
  expect(within(pane()).getByText('alice@example.com')).toBeTruthy();

  // Tab back returns to Raw.
  fireEvent.keyDown(firstRowBtn, { key: 'Tab', code: 'Tab' });
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(dataOnlyTsv));
});

it('cycles cURL Raw | Request via Tab lazily, collapses headers by default, never triggers link preview, and keeps ⌘C/Enter intact', async () => {
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_text_copy') return null;
    if (name === 'clipboard_open_url') return null;
    return baseInvoke(name, args);
  });

  const postCurl = [
    "curl 'https://api.example.test/v1/orders' \\",
    "  -H 'Authorization: Bearer tok_abc' \\",
    "  -H 'Content-Type: application/json' \\",
    "  --data-raw '{\"orderId\":42,\"paid\":true}'",
  ].join('\n');

  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    text: postCurl,
    characterCount: postCurl.length,
    files: [],
  };

  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));

  // Defaults to Raw tab and never triggers link preview network fetch for cURL commands.
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe(postCurl));
  expect(within(pane()).getByRole('tab', { name: 'Raw' }).getAttribute('aria-selected')).toBe('true');
  expect(within(pane()).getByRole('tab', { name: 'Request' }).getAttribute('aria-selected')).toBe('false');
  expect(pane().querySelector('.clipboard-curl-preview')).toBeNull();
  expect(calls('clipboard_link_preview')).toHaveLength(0);

  // Tab switches to concise Request overview: POST badge, URL copy (no Open link for POST), directly expanded headers (<= 5), pretty JSON body.
  const firstRowBtn = row('first').querySelector<HTMLButtonElement>('.history-row-select')!;
  act(() => firstRowBtn.focus());
  fireEvent.keyDown(firstRowBtn, { key: 'Tab', code: 'Tab' });
  await waitFor(() => expect(pane().querySelector('.clipboard-curl-preview')).toBeTruthy());
  expect(within(pane()).getByRole('tab', { name: 'Request' }).getAttribute('aria-selected')).toBe('true');
  expect(pane().querySelector('.clipboard-curl-preview [title]')).toBeNull();
  expect(pane().querySelector('.clipboard-curl-method')?.textContent).toBe('POST');
  expect(within(pane()).queryByRole('button', { name: 'Open Link' })).toBeNull();

  // Small header sets (<= 5) render expanded directly without a collapse button.
  expect(within(pane()).queryByRole('button', { name: /Headers/i })).toBeNull();
  const headersHeading = pane().querySelector('.clipboard-curl-headers-heading');
  expect(headersHeading?.querySelector('.clipboard-smart-jwt-section-label')?.textContent).toBe('Headers');
  expect(headersHeading?.querySelector('.clipboard-curl-count')?.textContent).toBe('2');
  expect(pane().querySelectorAll('.clipboard-curl-header-rows .clipboard-smart-row')).toHaveLength(2);

  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy Authorization' }));
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'Bearer tok_abc' }));

  // Pretty-formatted JSON body uses a clean "Body" label (no redundant "· JSON" suffix) and copies cleanly without shell quotes.
  const expectedBody = '{\n  "orderId": 42,\n  "paid": true\n}';
  expect(pane().querySelector('.clipboard-curl-body .clipboard-smart-jwt-section-label')?.textContent).toBe('Body');
  expect(pane().querySelector('.clipboard-curl-body .clipboard-smart-code')?.textContent).toBe(expectedBody);
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy Body' }));
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: expectedBody }));

  // Whole-record ⌘C and Enter keep original cURL command intact.
  const recordCopiesBefore = calls('clipboard_record_copy').length;
  const recordUsesBefore = calls('clipboard_record_use').length;
  fireEvent.keyDown(firstRowBtn, { key: 'c', code: 'KeyC', metaKey: true });
  await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(recordCopiesBefore + 1));
  expect(calls('clipboard_record_copy').at(-1)?.[1]).toEqual({ recordId: 'first' });

  fireEvent.keyDown(firstRowBtn, { key: 'Enter', code: 'Enter' });
  await waitFor(() => expect(calls('clipboard_record_use')).toHaveLength(recordUsesBefore + 1));
  expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'activate' });

  // GET cURL also keeps Open Link hidden and copies URL cleanly without network link preview.
  const getCurl = "curl -H 'Accept: application/json' 'https://api.example.test/v1/status?verbose=1'";
  first().text = getCurl;
  await emit('clipboard_changed', 2);
  await waitFor(() => expect(pane().querySelector('.clipboard-curl-method')?.textContent).toBe('GET'));
  expect(pane().querySelector('.clipboard-curl-body')).toBeNull();
  expect(within(pane()).queryByRole('button', { name: 'Open Link' })).toBeNull();
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy URL' }));
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'https://api.example.test/v1/status?verbose=1' }));
  expect(calls('clipboard_open_url')).toHaveLength(0);
  expect(calls('clipboard_link_preview')).toHaveLength(0);

  // Larger header sets (> 5) collapse by default and toggle on click.
  const manyHeadersCurl = [
    'curl -X POST https://api.example.test/v1/many',
    "-H 'Accept: application/json'",
    "-H 'Content-Type: application/json'",
    "-H 'Authorization: Bearer tok_many'",
    "-H 'X-Request-Id: req_123'",
    "-H 'X-Trace-Id: trace_456'",
    "-H 'User-Agent: Nami/1.0'",
  ].join(' ');
  first().text = manyHeadersCurl;
  await emit('clipboard_changed', 3);
  await waitFor(() => expect(within(pane()).queryByRole('button', { name: /Headers/i })).toBeTruthy());
  const manyToggle = within(pane()).getByRole('button', { name: /Headers/i });
  expect(manyToggle.getAttribute('aria-expanded')).toBe('false');
  expect(pane().querySelector('.clipboard-curl-headers-heading')).toBeNull();
  expect(pane().querySelector('.clipboard-curl-header-rows')).toBeNull();
  fireEvent.click(manyToggle);
  await waitFor(() => expect(manyToggle.getAttribute('aria-expanded')).toBe('true'));
  expect(pane().querySelectorAll('.clipboard-curl-header-rows .clipboard-smart-row')).toHaveLength(6);
  fireEvent.click(manyToggle);
  await waitFor(() => expect(manyToggle.getAttribute('aria-expanded')).toBe('false'));
  expect(pane().querySelector('.clipboard-curl-header-rows')).toBeNull();
});

it('cycles URL Raw | Params via Tab lazily, decodes query and hash params, exports JSON, and keeps ⌘C/Enter intact', async () => {
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_text_copy') return null;
    return baseInvoke(name, args);
  });

  const richUrl = 'https://auth.example.test/cb?q=%E6%B5%8B%E8%AF%95+Nami&redirect_uri=https%3A%2F%2Fapp.test%2Fgo%3Fa%3D1&tag=v1&tag=v2&utm_source=share&debug';

  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    text: richUrl,
    characterCount: richUrl.length,
    files: [],
  };

  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));

  // Defaults to Raw tab with URL card (Link row only, zero clean-url row) and zero params preview DOM.
  await waitFor(() => expect(pane().querySelector('.clipboard-smart-url-source .clipboard-detail-text')?.textContent).toBe(richUrl));
  expect(within(pane()).getByRole('tab', { name: 'Raw' }).getAttribute('aria-selected')).toBe('true');
  expect(within(pane()).getByRole('tab', { name: 'Params' }).getAttribute('aria-selected')).toBe('false');
  expect(pane().querySelector('.clipboard-smart-url [data-meta="clean-url"]')).toBeNull();
  expect(pane().querySelector('.clipboard-url-params-preview')).toBeNull();

  // Tab switches to Params tab: omits duplicate Clean row and shows decoded rows, repeated keys, empty value placeholder without copy button, zero native title.
  const firstRowBtn = row('first').querySelector<HTMLButtonElement>('.history-row-select')!;
  act(() => firstRowBtn.focus());
  fireEvent.keyDown(firstRowBtn, { key: 'Tab', code: 'Tab' });
  await waitFor(() => expect(pane().querySelector('.clipboard-url-params-preview')).toBeTruthy());
  expect(within(pane()).getByRole('tab', { name: 'Params' }).getAttribute('aria-selected')).toBe('true');
  expect(pane().querySelector('.clipboard-url-params-preview [title]')).toBeNull();
  expect(pane().querySelector('.clipboard-url-params-preview [data-meta="clean-url"]')).toBeNull();

  expect(pane().querySelector('.clipboard-url-params-heading')?.textContent).toBe('Query Params6');

  const rows = [...pane().querySelectorAll('.clipboard-url-params-preview .clipboard-url-params-rows .clipboard-smart-row')];
  expect(rows).toHaveLength(6);
  expect(rows.map((r) => [
    r.querySelector('.clipboard-smart-key')?.textContent,
    r.querySelector('.clipboard-smart-value')?.textContent,
  ])).toEqual([
    ['q', '测试 Nami'],
    ['redirect_uri', 'https://app.test/go?a=1'],
    ['tag', 'v1'],
    ['tag', 'v2'],
    ['utm_source', 'share'],
    ['debug', '—'],
  ]);
  expect(rows[5].querySelector('button')).toBeNull();

  // Row copy copies decoded value.
  fireEvent.click(within(pane()).getByRole('button', { name: 'Copy redirect_uri' }));
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({ text: 'https://app.test/go?a=1' }));

  // Copy all params uses a clean icon-only button (no visible "JSON" text label) and groups repeated keys into an array.
  const copyJsonBtn = within(pane()).getByRole('button', { name: 'Copy all params' });
  expect(copyJsonBtn.textContent?.trim()).toBe('');
  fireEvent.click(copyJsonBtn);
  await waitFor(() => expect(calls('clipboard_text_copy').at(-1)?.[1]).toEqual({
    text: JSON.stringify({
      q: '测试 Nami',
      redirect_uri: 'https://app.test/go?a=1',
      tag: ['v1', 'v2'],
      utm_source: 'share',
      debug: '',
    }, null, 2),
  }));

  // Whole-record ⌘C and Enter keep original URL intact.
  const recordCopiesBefore = calls('clipboard_record_copy').length;
  const recordUsesBefore = calls('clipboard_record_use').length;
  fireEvent.keyDown(firstRowBtn, { key: 'c', code: 'KeyC', metaKey: true });
  await waitFor(() => expect(calls('clipboard_record_copy')).toHaveLength(recordCopiesBefore + 1));
  expect(calls('clipboard_record_copy').at(-1)?.[1]).toEqual({ recordId: 'first' });

  fireEvent.keyDown(firstRowBtn, { key: 'Enter', code: 'Enter' });
  await waitFor(() => expect(calls('clipboard_record_use')).toHaveLength(recordUsesBefore + 1));
  expect(calls('clipboard_record_use').at(-1)?.[1]).toEqual({ recordId: 'first', action: 'activate' });

  // SPA hash query shows Hash Params heading without a Clean row.
  first().text = 'https://app.example.test/#/callback?code=abc123&state=hello+world';
  await emit('clipboard_changed', 2);
  await waitFor(() => expect(pane().querySelector('.clipboard-url-params-heading')?.textContent).toBe('Hash Params2'));
  expect(pane().querySelector('.clipboard-url-params-preview [data-meta="clean-url"]')).toBeNull();

  // Trivial single short param URL suppresses Params tab and falls back cleanly to Raw.
  first().text = 'https://example.test/list?page=2';
  await emit('clipboard_changed', 3);
  await waitFor(() => expect(pane().querySelector('.clipboard-smart-url-source .clipboard-detail-text')?.textContent).toBe('https://example.test/list?page=2'));
  expect(within(pane()).queryByRole('tab', { name: 'Params' })).toBeNull();
});

it('reports failures on derived smart-card copy, missing-image enlarge, and empty/unavailable single-file Content preview', async () => {
  bridge.snapshot.capabilities.nativeChrome = true;
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  let previewResponse: { text: string; isCode: boolean; truncated: boolean } | Error = { text: '', isCode: false, truncated: false };
  let enlargeError: Error | null = new Error('clipboard_file_missing');
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_text_copy') throw new Error('copy_failed');
    if (name === 'clipboard_image_enlarge' && enlargeError) throw enlargeError;
    if (name === 'clipboard_file_text_preview') {
      if (previewResponse instanceof Error) throw previewResponse;
      return previewResponse;
    }
    return baseInvoke(name, args);
  });

  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    text: '#FF3366',
    files: [],
  };
  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));

  // 1) Smart card derived copy failure emits copyFailed toast.
  const copyHexBtn = await within(pane()).findByRole('button', { name: 'Copy HEX' });
  fireEvent.click(copyHexBtn);
  await waitFor(() => expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('copyFailed'));

  // 2) Enlarge on missing image file emits copyFileMissing toast; generic error emits previewUnavailable.
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'image',
    text: '',
    files: [{ path: '/tmp/missing.png', name: 'missing.png', exists: true, isDir: false, isImage: true, iconDataUrl: null }],
  };
  await emit('clipboard_changed', 11);
  const enlargeBtn = await within(pane()).findByRole('button', { name: 'Enlarge' });
  fireEvent.click(enlargeBtn);
  await waitFor(() => expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('copyFileMissing'));

  enlargeError = new Error('image_too_large');
  fireEvent.click(enlargeBtn);
  await waitFor(() => expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('previewUnavailable'));

  // 3) Single text file: empty content and unavailable content keep File | Content tabs visible with clear message and hide toolbar Copy/Paste.
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'files',
    text: JSON.stringify(['/tmp/empty.txt']),
    files: [{ path: '/tmp/empty.txt', name: 'empty.txt', exists: true, isDir: false, isImage: false, textPreviewable: true, iconDataUrl: null }],
  };
  await emit('clipboard_changed', 12);
  fireEvent.click(await within(pane()).findByRole('tab', { name: 'Content' }));
  await waitFor(() => expect(within(pane()).getByRole('status').textContent).toBe('This file is empty'));
  expect(within(pane()).getByRole('tab', { name: 'File' })).toBeTruthy();
  expect(pane().querySelector('[data-action="copy"]')).toBeNull();

  fireEvent.click(within(pane()).getByRole('tab', { name: 'File' }));
  previewResponse = new Error('clipboard_file_unpreviewable');
  await emit('clipboard_changed', 13);
  fireEvent.click(await within(pane()).findByRole('tab', { name: 'Content' }));
  await waitFor(() => expect(within(pane()).getByRole('status').textContent).toBe('Unable to preview file content'));
  expect(document.querySelector('.clipboard-feedback-toast')?.getAttribute('data-feedback-kind')).toBe('previewUnavailable');
});

it('shows detail toolbar Translate only for plain, markdown, and table text records', async () => {
  const allowedSamples = [
    { id: 'plain', text: 'Background sync paused until verification completes.' },
    { id: 'instruction', text: 'type your name here' },
    { id: 'ftp', text: 'ftp://ftp.example.com/pub/release.tar.gz' },
    { id: 'ftps', text: 'ftps://files.example.org/backup' },
    { id: 'plain-entity', text: '&lt;p&gt;Scheduled maintenance notice&lt;/p&gt;' },
    { id: 'plain-escape', text: 'First line\\nSecond line' },
    { id: 'plain-percent', text: 'Scheduled%20maintenance%20notice' },
    { id: 'markdown', text: '## Release Notes\n\n- **Faster startup** — [Docs](https://example.com).' },
    { id: 'table', text: 'Plan\tPrice\tStorage\nStarter\t$9\t50 GB\nPro\t$29\t500 GB' },
  ];
  const excludedSamples = [
    { id: 'json', text: '{"error":{"message":"Payment declined","retryable":true}}' },
    { id: 'code-html', text: '<div class="banner"><h3>Maintenance Notice</h3></div>' },
    { id: 'code-ts', text: 'export async function fetchProfile(id: string) {\n  return request(`/api/users/${id}`);\n}' },
    { id: 'token-key', text: 'ghp_1234567890abcdef1234567890abcdef1234' },
    { id: 'token-jwt', text: 'eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U' },
    { id: 'image-data', text: '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8"/></svg>' },
    { id: 'file-path', text: '~/Documents/notes.txt' },
    { id: 'time', text: '0 9 * * 1-5' },
    { id: 'number', text: '0xdeadbeef' },
    { id: 'ip', text: '192.168.1.0/24' },
    { id: 'id', text: '550e8400-e29b-41d4-a716-446655440000' },
    { id: 'terminal', text: 'git status --short' },
    { id: 'sql', text: 'SELECT id, title FROM clipboard_records;' },
    { id: 'curl', text: 'curl -X POST https://api.example.test/v1/items -H "Accept: application/json"' },
  ];

  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;

  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    textSubtype: undefined,
    text: allowedSamples[0].text,
    characterCount: allowedSamples[0].text.length,
    files: [],
  };
  await mount('clipboard');
  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });

  let revision = 1;
  const checkSample = async (sample: { id: string; text: string }, expectTranslate: boolean) => {
    records[1] = {
      ...first(),
      id: 'first',
      kind: 'text',
      textSubtype: undefined,
      text: sample.text,
      characterCount: sample.text.length,
      files: [],
    };
    await emit('clipboard_changed', ++revision);
    await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe(sample.text));
    const translateBtn = within(detail).queryByRole('button', { name: 'Translate' });
    if (expectTranslate) {
      expect(translateBtn, `allowed: ${sample.id}`).not.toBeNull();
    } else {
      expect(translateBtn, `excluded: ${sample.id}`).toBeNull();
    }
  };

  for (const sample of allowedSamples) {
    await checkSample(sample, true);
  }
  for (const sample of excludedSamples) {
    await checkSample(sample, false);
  }
});

it('gates detail smart tabs, inspector cards, single-file Content preview, image QR, image palette, and link previews while preserving Translate', async () => {
  const origInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_image_qr_codes') return ['https://qr.example.com'];
    if (name === 'clipboard_file_text_preview') return { text: 'console.log("hi");', isCode: true, truncated: false };
    if (name === 'clipboard_link_preview_get') return { title: 'Example Domain', imageUrl: null, finalUrl: null, imagePending: false };
    return origInvoke(name, args);
  });

  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;

  // 1) Markdown with markdown: false hides Preview tab, keeps Translate available.
  bridge.snapshot.clipboardControls.smartViews = { ...DEFAULT_SMART_VIEWS, markdown: false };
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    text: '## Release Notes\n\n- [Docs](https://example.com) startup',
    characterCount: 44,
    files: [],
  };
  await mount('clipboard');
  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toContain('Release Notes'));
  expect(within(detail).queryByRole('tab', { name: 'Preview' })).toBeNull();
  expect(within(detail).getByRole('button', { name: 'Translate' })).toBeTruthy();

  // Re-enabling markdown restores tab; turning off while Preview tab is active resets back to raw text.
  await emit('clipboard_controls_changed', {
    ...bridge.snapshot.clipboardControls,
    smartViews: { ...DEFAULT_SMART_VIEWS, markdown: true },
  });
  const previewTab = await within(detail).findByRole('tab', { name: 'Preview' });
  fireEvent.click(previewTab);
  await waitFor(() => expect(detail.querySelector('.clipboard-markdown-preview')).not.toBeNull());
  await emit('clipboard_controls_changed', {
    ...bridge.snapshot.clipboardControls,
    smartViews: { ...DEFAULT_SMART_VIEWS, markdown: false },
  });
  await waitFor(() => expect(within(detail).queryByRole('tab', { name: 'Preview' })).toBeNull());
  expect(detail.querySelector('.clipboard-markdown-preview')).toBeNull();

  // 2) Single text file with filePreview: false hides Content tab and avoids file text preview IPC.
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'files',
    text: '/tmp/app.ts',
    files: [{ path: '/tmp/app.ts', name: 'app.ts', exists: true, isDir: false, isImage: false, previewable: false, textPreviewable: true, iconDataUrl: null }],
  };
  bridge.snapshot.clipboardControls.smartViews = { ...DEFAULT_SMART_VIEWS, filePreview: false };
  await emit('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
  await emit('clipboard_changed', 2);
  await waitFor(() => expect(detail.querySelector('.clipboard-smart-files')).not.toBeNull());
  expect(within(detail).queryByRole('tab', { name: 'Content' })).toBeNull();
  expect(calls('clipboard_file_text_preview')).toHaveLength(0);

  // 3) Color with color: false omits color inspector card.
  records[1] = {
    ...records[1],
    id: 'first',
    kind: 'text',
    textSubtype: 'color',
    text: '#3b82f6',
    characterCount: 7,
    files: [],
  };
  bridge.snapshot.clipboardControls.smartViews = { ...DEFAULT_SMART_VIEWS, color: false };
  await emit('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
  await emit('clipboard_changed', 3);
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('#3b82f6'));
  expect(detail.querySelector('.clipboard-smart-color')).toBeNull();

  // 4) Link with urls group disabled suppresses URL Params tab, link preview IPC, and embedded URL card (renders raw link directly).
  records[1] = {
    ...records[1],
    id: 'first',
    kind: 'text',
    textSubtype: 'link',
    text: 'https://example.com/?a=1&utm_source=x',
    characterCount: 37,
    files: [],
  };
  bridge.snapshot.clipboardControls.smartViews = { ...DEFAULT_SMART_VIEWS, urls: false };
  await emit('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
  await emit('clipboard_changed', 4);
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('https://example.com/?a=1&utm_source=x'));
  expect(detail.querySelector('.clipboard-smart-url')).toBeNull();
  expect(within(detail).queryByRole('tab', { name: 'Params' })).toBeNull();
  expect(calls('clipboard_link_preview_get')).toHaveLength(0);

  // 5) Image with imageQr: false & imagePalette: false suppresses QR IPC, QR bar, and palette bar.
  records[1] = {
    ...records[1],
    id: 'first',
    kind: 'image',
    text: '',
    textSubtype: undefined,
    width: 100,
    height: 100,
    files: [],
  };
  bridge.snapshot.clipboardControls.smartViews = { ...DEFAULT_SMART_VIEWS, imageQr: false, imagePalette: false };
  await emit('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
  await emit('clipboard_changed', 5);
  await waitFor(() => expect(detail.querySelector('.clipboard-image-preview')).not.toBeNull());
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 200));
  });
  expect(calls('clipboard_image_qr_codes')).toHaveLength(0);
  expect(detail.querySelector('.clipboard-smart-qr')).toBeNull();
  expect(detail.querySelector('.clipboard-smart-palette')).toBeNull();
});

it('formats zh-CN smart copy aria-labels cleanly without extra spaces and uses concise file path copy label', async () => {
  bridge.snapshot.locale = 'zh-CN';
  const richUrl = 'https://auth.example.test/cb?foo=bar&lang=zh-CN';
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    text: '*/15 9-18 * * 1-5',
    characterCount: 17,
    files: [],
  };
  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: '展开预览' }));

  const zhPane = () => screen.getByRole('region', { name: '剪贴板预览' });
  expect(await within(zhPane()).findByRole('button', { name: '复制含义' })).toBeTruthy();
  expect(within(zhPane()).getByRole('button', { name: '复制第 1 次' })).toBeTruthy();

  records[1] = {
    ...records[1],
    kind: 'files',
    text: JSON.stringify(['/tmp/report.pdf']),
    files: [{ path: '/tmp/report.pdf', name: 'report.pdf', exists: true, isDir: false, isImage: false, iconDataUrl: null }],
  };
  await emit('clipboard_changed', 2);
  expect(await within(zhPane()).findByRole('button', { name: '复制路径：report.pdf' })).toBeTruthy();

  records[1] = {
    ...records[1],
    kind: 'text',
    text: richUrl,
    characterCount: richUrl.length,
    files: [],
  };
  await emit('clipboard_changed', 3);
  await waitFor(() => expect(within(zhPane()).getByRole('tab', { name: '参数' })).toBeTruthy());
  fireEvent.click(within(zhPane()).getByRole('tab', { name: '参数' }));
  expect(await within(zhPane()).findByRole('button', { name: '复制全部参数' })).toBeTruthy();
  expect(within(zhPane()).getByRole('button', { name: '复制 foo' })).toBeTruthy();
});

it('falls back single image files to plain file card without image preview or palette when imageFilePreview is disabled while keeping raw images intact', async () => {
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'files',
    text: JSON.stringify(['/tmp/photo.png']),
    files: [{ path: '/tmp/photo.png', name: 'photo.png', exists: true, isDir: false, isImage: true, previewable: true, iconDataUrl: 'data:image/png;base64,aWNvbg==' }],
  };
  records[2] = {
    ...first(),
    id: 'raw-img',
    kind: 'image',
    text: '',
    width: 120,
    height: 90,
    files: [],
  };
  bridge.snapshot.clipboardControls.smartViews = { ...DEFAULT_SMART_VIEWS, imageFilePreview: false };
  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));

  const detail = pane();
  await waitFor(() => expect(detail.querySelector('.clipboard-smart-files')).not.toBeNull());
  expect(detail.querySelector('.clipboard-image-preview')).toBeNull();
  expect(detail.querySelector('.clipboard-smart-palette')).toBeNull();
  expect(detail.querySelector('.clipboard-smart-file-head .clipboard-file img')?.getAttribute('src')).toBe('data:image/png;base64,aWNvbg==');

  // Hot-enabling imageFilePreview immediately switches the active single image file to full image preview.
  bridge.snapshot.clipboardControls.smartViews = { ...DEFAULT_SMART_VIEWS, imageFilePreview: true };
  await emit('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
  await waitFor(() => expect(detail.querySelector('.clipboard-image-preview')).not.toBeNull());

  // Disabling the imagesColors group also disables single image file preview, while raw clipboard images still render.
  bridge.snapshot.clipboardControls.smartViews = { ...DEFAULT_SMART_VIEWS, imagesColors: false };
  await emit('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
  await waitFor(() => expect(detail.querySelector('.clipboard-image-preview')).toBeNull());
  expect(detail.querySelector('.clipboard-smart-files')).not.toBeNull();

  fireEvent.mouseMove(row('raw-img'), { clientX: 40, clientY: 90 });
  await waitFor(() => expect(detail.querySelector('.clipboard-image-preview')).not.toBeNull());
});

it('uses unified Raw tab in English and semantic zh-CN raw labels while keeping Image and File tabs unchanged', async () => {
  const cases: {
    label: string;
    record: Partial<ReturnType<typeof first>>;
    expectedEn: string[];
    expectedZh: string[];
    expectedFirstDataTab: string;
  }[] = [
    {
      label: 'inline-svg',
      record: {
        kind: 'text',
        text: '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8"/></svg>',
        files: [],
      },
      expectedEn: ['Raw', 'Preview'],
      expectedZh: ['源码', '预览'],
      expectedFirstDataTab: 'raw',
    },
    {
      label: 'json',
      record: { kind: 'text', text: '{"service":"nami","ok":true}', files: [] },
      expectedEn: ['Raw', 'Pretty', 'Minified'],
      expectedZh: ['源码', '格式化', '压缩'],
      expectedFirstDataTab: 'raw',
    },
    {
      label: 'markdown',
      record: { kind: 'text', text: '# Heading\n\n- [Docs](https://example.com) item', files: [] },
      expectedEn: ['Raw', 'Preview'],
      expectedZh: ['源码', '预览'],
      expectedFirstDataTab: 'raw',
    },
    {
      label: 'url',
      record: { kind: 'text', text: 'https://example.com/search?q=nami&lang=zh-CN', files: [] },
      expectedEn: ['Raw', 'Params'],
      expectedZh: ['链接', '参数'],
      expectedFirstDataTab: 'raw',
    },
    {
      label: 'table',
      record: { kind: 'text', text: 'Name\tRole\nAlice\tAdmin\nBob\tUser', files: [] },
      expectedEn: ['Raw', 'Table'],
      expectedZh: ['原文', '表格'],
      expectedFirstDataTab: 'raw',
    },
    {
      label: 'curl',
      record: { kind: 'text', text: 'curl -X POST https://api.example.com/v1/items -H "Content-Type: application/json"', files: [] },
      expectedEn: ['Raw', 'Request'],
      expectedZh: ['原文', '请求'],
      expectedFirstDataTab: 'raw',
    },
    {
      label: 'image-ocr',
      record: {
        kind: 'image',
        text: '',
        width: 120,
        height: 90,
        imageIndexStatus: 'indexed',
        ocrText: 'Banner OCR text',
        files: [],
      },
      expectedEn: ['Image', 'Text'],
      expectedZh: ['图片', '文本'],
      expectedFirstDataTab: 'image',
    },
    {
      label: 'single-file',
      record: {
        kind: 'files',
        text: JSON.stringify(['/tmp/notes.txt']),
        files: [{ path: '/tmp/notes.txt', name: 'notes.txt', exists: true, isDir: false, isImage: false, textPreviewable: true, iconDataUrl: null }],
      },
      expectedEn: ['File', 'Content'],
      expectedZh: ['文件', '内容'],
      expectedFirstDataTab: 'file',
    },
  ];

  const readTabLabels = (detailEl: HTMLElement) => {
    const tabs = [...detailEl.querySelectorAll<HTMLButtonElement>('.clipboard-detail-toolbar > .clipboard-detail-mode [role="tab"]')];
    return {
      labels: tabs.map((tab) => tab.textContent ?? ''),
      firstDataTab: tabs[0]?.dataset.tab ?? '',
    };
  };

  records[1] = { ...first(), id: 'first', ...cases[0].record };
  await mount('clipboard');
  await waitFor(() => expect(row('first')).toBeTruthy());
  fireEvent.click(screen.getByRole('button', { name: 'Expand preview' }));

  let version = 1;
  for (const item of cases) {
    records[1] = {
      ...first(),
      id: 'first',
      ...item.record,
      characterCount: (item.record.text ?? '').length,
    };
    version += 1;
    await emit('clipboard_changed', version);
    await waitFor(() => {
      const state = readTabLabels(pane());
      expect(state.labels).toEqual(item.expectedEn);
      expect(state.firstDataTab).toBe(item.expectedFirstDataTab);
    });
  }

  bridge.snapshot.locale = 'zh-CN';
  await emit('locale_changed', 'zh-CN');
  const zhPane = () => screen.getByRole('region', { name: '剪贴板预览' });

  for (const item of cases) {
    records[1] = {
      ...first(),
      id: 'first',
      ...item.record,
      characterCount: (item.record.text ?? '').length,
    };
    version += 1;
    await emit('clipboard_changed', version);
    await waitFor(() => {
      const state = readTabLabels(zhPane());
      expect(state.labels).toEqual(item.expectedZh);
      expect(state.firstDataTab).toBe(item.expectedFirstDataTab);
    });
  }
});

it('evicts cached link preview by recordId on clipboard_changed/delete and clears image OCR on standalone clipboard_cache_cleared', async () => {
  let linkCallsForFirst = 0;
  let linkCallsForSecond = 0;
  let ocrCalls = 0;
  const original = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_link_preview_get') {
      const recordId = (args as { recordId?: string })?.recordId;
      if (recordId === 'first') {
        linkCallsForFirst += 1;
        return { title: `First Title #${linkCallsForFirst}`, imageUrl: null };
      }
      if (recordId === 'second') {
        linkCallsForSecond += 1;
        return { title: `Second Title #${linkCallsForSecond}`, imageUrl: null };
      }
    }
    if (name === 'clipboard_image_text_extract') {
      ocrCalls += 1;
      return `OCR #${ocrCalls}`;
    }
    return original(name, args);
  });

  bridge.snapshot.capabilities.imageOcr = true;
  records = [
    { ...first(), id: 'first', kind: 'text', textSubtype: 'link', text: 'https://example.test/first', characterCount: 26, files: [] },
    { ...first(), id: 'second', kind: 'text', textSubtype: 'link', text: 'https://example.test/second', characterCount: 27, files: [] },
    {
      ...first(),
      id: 'img',
      kind: 'image',
      text: '',
      width: 64,
      height: 64,
      imageIndexStatus: 'unindexed',
      files: [],
    },
  ];
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;

  await mount('clipboard');
  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('First Title #1'));

  // Cache second link preview too.
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'second' });
  await waitFor(() => expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('Second Title #1'));

  // Targeted clipboard_changed for 'first' evicts 'first' from detailLinkPreviewCache while keeping 'second'.
  await emit('clipboard_changed', { revision: 10, recordId: 'first' });
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'first' });
  await waitFor(() => expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('First Title #2'));
  expect(linkCallsForFirst).toBe(2);

  // Returning to 'second' still hits cache (no extra fetch).
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'second' });
  await waitFor(() => expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('Second Title #1'));
  expect(linkCallsForSecond).toBe(1);

  // Unscoped immediate clipboard_changed clears detailLinkPreviewCache across all records.
  await emit('clipboard_changed', { revision: 11, immediate: true });
  await waitFor(() => expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('Second Title #2'));
  expect(linkCallsForSecond).toBe(2);

  // Standalone clipboard_cache_cleared resets imageOcr state so OCR re-runs on Text tab.
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'img' });
  const textTab = await within(detail).findByRole('tab', { name: 'Text' });
  fireEvent.click(textTab);
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('OCR #1'));
  await emit('clipboard_cache_cleared', null);
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')).toBeNull());
  fireEvent.click(within(detail).getByRole('tab', { name: 'Image' }));
  fireEvent.click(within(detail).getByRole('tab', { name: 'Text' }));
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('OCR #2'));
  expect(ocrCalls).toBe(2);
});

it('invalidates paletteCache on targeted and immediate clipboard_changed events', async () => {
  let fillRgb: [number, number, number] = [255, 0, 0];
  const getContext = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(() => {
    const data = new Uint8ClampedArray(48 * 48 * 4);
    for (let i = 0; i < data.length; i += 4) {
      data[i] = fillRgb[0];
      data[i + 1] = fillRgb[1];
      data[i + 2] = fillRgb[2];
      data[i + 3] = 255;
    }
    return {
      drawImage: vi.fn(),
      getImageData: vi.fn(() => ({ data })),
    } as unknown as CanvasRenderingContext2D;
  });

  try {
    records = [
      { ...first(), id: 'first', kind: 'image', text: '', width: 48, height: 48, size: 1024, characterCount: null, files: [] },
      { ...first(), id: 'second', kind: 'image', text: '', width: 48, height: 48, size: 1024, characterCount: null, files: [] },
    ];
    bridge.snapshot.window.clipboardVisible = true;
    bridge.snapshot.window.clipboardDetailVisible = true;
    bridge.snapshot.window.clipboardDetailId = 'first';
    bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;

    const triggerImgLoad = async () => {
      const img = await waitFor(() => {
        const node = pane().querySelector<HTMLImageElement>('.clipboard-image-preview img');
        expect(node).toBeTruthy();
        return node!;
      });
      Object.defineProperties(img, {
        naturalWidth: { value: 48, configurable: true },
        naturalHeight: { value: 48, configurable: true },
      });
      fireEvent.load(img);
    };

    await mount('clipboard');
    await triggerImgLoad();
    await waitFor(() => expect(pane().querySelector('.clipboard-palette-hex')?.textContent).toBe('#FF0000'));
    const callsAfterA = getContext.mock.calls.length;

    fillRgb = [0, 255, 0];
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'second' });
    await triggerImgLoad();
    await waitFor(() => expect(pane().querySelector('.clipboard-palette-hex')?.textContent).toBe('#00FF00'));
    const callsAfterB = getContext.mock.calls.length;
    expect(callsAfterB).toBeGreaterThan(callsAfterA);

    // Targeted invalidation for first clears first palette cache while preserving second.
    fillRgb = [0, 0, 255];
    await emit('clipboard_changed', { revision: 10, recordId: 'first' });
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'first' });
    await triggerImgLoad();
    await waitFor(() => expect(pane().querySelector('.clipboard-palette-hex')?.textContent).toBe('#0000FF'));
    const callsAfterReloadA = getContext.mock.calls.length;
    expect(callsAfterReloadA).toBeGreaterThan(callsAfterB);

    // second still hits palette cache (no new getContext call).
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'second' });
    await triggerImgLoad();
    await waitFor(() => expect(pane().querySelector('.clipboard-palette-hex')?.textContent).toBe('#00FF00'));
    expect(getContext.mock.calls.length).toBe(callsAfterReloadA);

    // Switch back to first, then emit unscoped immediate clipboard_changed to clear paletteCache across all records.
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'first' });
    await triggerImgLoad();
    await waitFor(() => expect(pane().querySelector('.clipboard-palette-hex')?.textContent).toBe('#0000FF'));
    const callsBeforeImmediate = getContext.mock.calls.length;

    fillRgb = [255, 255, 0];
    await emit('clipboard_changed', { revision: 11, immediate: true });
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'second' });
    await triggerImgLoad();
    await waitFor(() => expect(pane().querySelector('.clipboard-palette-hex')?.textContent).toBe('#FFFF00'));
    expect(getContext.mock.calls.length).toBeGreaterThan(callsBeforeImmediate);
  } finally {
    getContext.mockRestore();
  }
});

it('caches smart view tab derivations across Raw <-> Tab toggles and clears on edit, delete, and toggle-off', async () => {
  const jsonSpy = vi.spyOn(smartDetailModule, 'formatSmartJson');
  const mdSpy = vi.spyOn(smartDetailModule, 'parseMarkdownBlocks');
  const curlSpy = vi.spyOn(smartDetailModule, 'parseCurlRequest');
  const urlSpy = vi.spyOn(smartDetailModule, 'parseUrlQueryParams');

  try {
    const template = first();
    records = [
      { ...template, id: 'first', kind: 'text', text: '{"alpha":1,"beta":2}', characterCount: 19, files: [] },
      { ...template, id: 'md-rec', kind: 'text', text: '# Heading\n\n- [Docs](https://example.com) item', characterCount: 41, files: [] },
      { ...template, id: 'curl-rec', kind: 'text', text: 'curl -X POST https://api.example.test/items -H "Accept: application/json"', characterCount: 73, files: [] },
      { ...template, id: 'url-rec', kind: 'text', text: 'https://example.test/search?q=nami&page=2', characterCount: 41, files: [] },
    ];
    bridge.snapshot.window.clipboardVisible = true;
    bridge.snapshot.window.clipboardDetailVisible = true;
    bridge.snapshot.window.clipboardDetailId = 'first';
    bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;

    await mount('clipboard');
    const detail = await screen.findByRole('region', { name: 'Clipboard preview' });

    // JSON Pretty: Raw -> Pretty (parse #1) -> Raw -> Pretty (cache hit, still 1 call).
    await within(detail).findByRole('tab', { name: 'Pretty' });
    fireEvent.click(within(detail).getByRole('tab', { name: 'Pretty' }));
    await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toContain('\n'));
    expect(jsonSpy).toHaveBeenCalledTimes(1);

    fireEvent.click(within(detail).getByRole('tab', { name: 'Raw' }));
    fireEvent.click(within(detail).getByRole('tab', { name: 'Pretty' }));
    await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toContain('\n'));
    expect(jsonSpy).toHaveBeenCalledTimes(1);

    // Editing content invalidates stale cache entry.
    records[0] = { ...records[0], text: '{"alpha":99,"beta":2}' };
    await emit('clipboard_changed', { revision: 20, recordId: 'first' });
    await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toContain('99'));
    expect(jsonSpy).toHaveBeenCalledTimes(2);

    // Toggling json smart view off clears its cached entry.
    bridge.snapshot.clipboardControls.smartViews = { ...DEFAULT_SMART_VIEWS, json: false };
    await emit('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
    await waitFor(() => expect(within(detail).queryByRole('tab', { name: 'Pretty' })).toBeNull());
    bridge.snapshot.clipboardControls.smartViews = { ...DEFAULT_SMART_VIEWS, json: true };
    await emit('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
    await within(detail).findByRole('tab', { name: 'Pretty' });
    fireEvent.click(within(detail).getByRole('tab', { name: 'Pretty' }));
    await waitFor(() => expect(jsonSpy).toHaveBeenCalledTimes(3));

    // Markdown Raw <-> Preview hits cache on reopen.
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'md-rec' });
    fireEvent.click(await within(detail).findByRole('tab', { name: 'Preview' }));
    await waitFor(() => expect(detail.querySelector('.clipboard-markdown-preview')).not.toBeNull());
    expect(mdSpy).toHaveBeenCalledTimes(1);
    fireEvent.click(within(detail).getByRole('tab', { name: 'Raw' }));
    fireEvent.click(within(detail).getByRole('tab', { name: 'Preview' }));
    await waitFor(() => expect(detail.querySelector('.clipboard-markdown-preview')).not.toBeNull());
    expect(mdSpy).toHaveBeenCalledTimes(1);

    // Curl Raw <-> Request hits cache on reopen.
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'curl-rec' });
    fireEvent.click(await within(detail).findByRole('tab', { name: 'Request' }));
    await waitFor(() => expect(detail.querySelector('.clipboard-curl-preview')).not.toBeNull());
    expect(curlSpy).toHaveBeenCalledTimes(1);
    fireEvent.click(within(detail).getByRole('tab', { name: 'Raw' }));
    fireEvent.click(within(detail).getByRole('tab', { name: 'Request' }));
    await waitFor(() => expect(detail.querySelector('.clipboard-curl-preview')).not.toBeNull());
    expect(curlSpy).toHaveBeenCalledTimes(1);

    // URL Params Raw <-> Params hits cache on reopen, and immediate clipboard_changed clears cache.
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'url-rec' });
    fireEvent.click(await within(detail).findByRole('tab', { name: 'Params' }));
    await waitFor(() => expect(detail.querySelector('.clipboard-url-params-preview')).not.toBeNull());
    expect(urlSpy).toHaveBeenCalledTimes(1);
    fireEvent.click(within(detail).getByRole('tab', { name: 'Raw' }));
    fireEvent.click(within(detail).getByRole('tab', { name: 'Params' }));
    await waitFor(() => expect(detail.querySelector('.clipboard-url-params-preview')).not.toBeNull());
    expect(urlSpy).toHaveBeenCalledTimes(1);

    await emit('clipboard_changed', { revision: 23, immediate: true });
    fireEvent.click(within(detail).getByRole('tab', { name: 'Raw' }));
    fireEvent.click(within(detail).getByRole('tab', { name: 'Params' }));
    await waitFor(() => expect(urlSpy).toHaveBeenCalledTimes(2));
  } finally {
    bridge.snapshot.clipboardControls.smartViews = { ...DEFAULT_SMART_VIEWS };
    jsonSpy.mockRestore();
    mdSpy.mockRestore();
    curlSpy.mockRestore();
    urlSpy.mockRestore();
  }
});

it('clears fileTextPreviewCache and paletteCache + releases palette canvas when toggled off', async () => {
  let filePreviewCalls = 0;
  const original = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_file_text_preview') {
      filePreviewCalls += 1;
      return { text: `file content #${filePreviewCalls}`, isCode: false, truncated: false };
    }
    return original(name, args);
  });

  const releaseSpy = vi.spyOn(imagePaletteModule, 'releaseImagePaletteCanvas');
  const getContext = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(() => {
    const data = new Uint8ClampedArray(48 * 48 * 4);
    for (let i = 0; i < data.length; i += 4) {
      data[i] = 12;
      data[i + 1] = 120;
      data[i + 2] = 240;
      data[i + 3] = 255;
    }
    return {
      drawImage: vi.fn(),
      getImageData: vi.fn(() => ({ data })),
    } as unknown as CanvasRenderingContext2D;
  });

  try {
    const template = first();
    records = [
      {
        ...template,
        id: 'first',
        kind: 'files',
        text: JSON.stringify(['/tmp/notes.txt']),
        files: [{ path: '/tmp/notes.txt', name: 'notes.txt', exists: true, isDir: false, isImage: false, textPreviewable: true, iconDataUrl: null }],
      },
      {
        ...template,
        id: 'img-rec',
        kind: 'image',
        text: '',
        width: 48,
        height: 48,
        size: 1024,
        characterCount: null,
        files: [],
      },
    ];
    bridge.snapshot.window.clipboardVisible = true;
    bridge.snapshot.window.clipboardDetailVisible = true;
    bridge.snapshot.window.clipboardDetailId = 'first';
    bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;

    await mount('clipboard');
    const detail = await screen.findByRole('region', { name: 'Clipboard preview' });

    // File text preview: Content -> File -> Content hits cache (1 IPC call).
    fireEvent.click(await within(detail).findByRole('tab', { name: 'Content' }));
    await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('file content #1'));
    expect(filePreviewCalls).toBe(1);
    fireEvent.click(within(detail).getByRole('tab', { name: 'File' }));
    fireEvent.click(within(detail).getByRole('tab', { name: 'Content' }));
    await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('file content #1'));
    expect(filePreviewCalls).toBe(1);

    // Toggling filePreview off clears fileTextPreviewCacheRef.
    bridge.snapshot.clipboardControls.smartViews = { ...DEFAULT_SMART_VIEWS, filePreview: false };
    await emit('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
    await waitFor(() => expect(within(detail).queryByRole('tab', { name: 'Content' })).toBeNull());
    bridge.snapshot.clipboardControls.smartViews = { ...DEFAULT_SMART_VIEWS, filePreview: true };
    await emit('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
    fireEvent.click(await within(detail).findByRole('tab', { name: 'Content' }));
    await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('file content #2'));
    expect(filePreviewCalls).toBe(2);

    // Image palette: load image -> extract -> toggle imagePalette off clears paletteCache + releases canvas.
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'img-rec' });
    const img = await waitFor(() => {
      const node = detail.querySelector<HTMLImageElement>('.clipboard-image-preview img');
      expect(node).toBeTruthy();
      return node!;
    });
    Object.defineProperties(img, {
      complete: { value: true, configurable: true },
      naturalWidth: { value: 48, configurable: true },
      naturalHeight: { value: 48, configurable: true },
    });
    fireEvent.load(img);
    await waitFor(() => expect(detail.querySelector('.clipboard-palette-hex')?.textContent).toBe('#0C78F0'));
    const contextCallsBeforeOff = getContext.mock.calls.length;
    const releaseCallsBeforeOff = releaseSpy.mock.calls.length;

    bridge.snapshot.clipboardControls.smartViews = { ...DEFAULT_SMART_VIEWS, imagePalette: false };
    await emit('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
    await waitFor(() => expect(detail.querySelector('.clipboard-smart-palette')).toBeNull());
    expect(releaseSpy.mock.calls.length).toBeGreaterThan(releaseCallsBeforeOff);

    bridge.snapshot.clipboardControls.smartViews = { ...DEFAULT_SMART_VIEWS, imagePalette: true };
    await emit('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
    await waitFor(() => expect(detail.querySelector('.clipboard-palette-hex')?.textContent).toBe('#0C78F0'));
    expect(getContext.mock.calls.length).toBeGreaterThan(contextCallsBeforeOff);
  } finally {
    bridge.snapshot.clipboardControls.smartViews = { ...DEFAULT_SMART_VIEWS };
    releaseSpy.mockRestore();
    getContext.mockRestore();
  }
});

it('evicts detailCache and detailLinkPreviewCache in true LRU order', async () => {
  // 1) Unit check on detailLinkPreviewCache LRU (capacity 64).
  clearDetailLinkPreviewCache();
  for (let i = 1; i <= 64; i += 1) {
    putCachedDetailLinkPreview(`k${i}`, { title: `Title ${i}`, imageUrl: null });
  }
  expect(getCachedDetailLinkPreview('k1')?.title).toBe('Title 1'); // Promote k1 to MRU.
  putCachedDetailLinkPreview('k65', { title: 'Title 65', imageUrl: null });
  expect(getCachedDetailLinkPreview('k2')).toBeUndefined(); // k2 was LRU and evicted.
  expect(getCachedDetailLinkPreview('k1')?.title).toBe('Title 1');
  clearDetailLinkPreviewCache();

  // 2) UI check on detailCacheRef LRU (capacity 6).
  const original = bridge.invoke.getMockImplementation()!;
  const template = first();

  records = Array.from({ length: 7 }, (_, idx) => ({
    ...template,
    id: idx === 0 ? 'first' : `r${idx + 1}`,
    kind: 'text',
    text: `Record body ${idx + 1}`,
    characterCount: 13,
    files: [],
  }));
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;

  await mount('clipboard');
  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('Record body 1'));

  // Populate r2..r6 into detailCacheRef.
  for (const id of ['r2', 'r3', 'r4', 'r5', 'r6']) {
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: id });
    await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe(`Record body ${id.slice(1)}`));
  }

  // Re-open first so true LRU promotes first above r2.
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'first' });
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('Record body 1'));

  // Load r7 -> evicts r2 (LRU), keeps first.
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'r7' });
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('Record body 7'));

  // Hold detail fetches pending: first renders synchronously from cache, whereas evicted r2 must wait for fetch.
  const pendingResolvers: Array<(value: ClipboardDetailData) => void> = [];
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_record_detail') {
      return new Promise<ClipboardDetailData>((resolve) => {
        pendingResolvers.push(resolve);
      });
    }
    return original(name, args);
  });

  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'first' });
  expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('Record body 1');

  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'r2' });
  expect(detail.querySelector('.clipboard-detail-text')).toBeNull();
  for (const resolve of pendingResolvers) {
    resolve(structuredClone(records[1]));
  }
});

it('zeroes temporary canvas after rasterizeVectorImageForEnlarge and rejects > 64 MP ClipboardImageDataPreview', async () => {
  const createdCanvases: HTMLCanvasElement[] = [];
  const origCreateElement = document.createElement.bind(document);
  const createSpy = vi.spyOn(document, 'createElement').mockImplementation(((tagName: string, options?: ElementCreationOptions) => {
    const el = origCreateElement(tagName, options);
    if (tagName.toLowerCase() === 'canvas') createdCanvases.push(el as HTMLCanvasElement);
    return el;
  }) as typeof document.createElement);
  const ctxSpy = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
    clearRect: vi.fn(),
    drawImage: vi.fn(),
  } as unknown as CanvasRenderingContext2D);
  const dataUrlSpy = vi.spyOn(HTMLCanvasElement.prototype, 'toDataURL').mockReturnValue('data:image/png;base64,QUJD');

  try {
    const img = origCreateElement('img');
    const result = rasterizeVectorImageForEnlarge(img, 24, 24);
    expect(result.imageBase64).toBe('QUJD');
    expect(createdCanvases).toHaveLength(1);
    expect(createdCanvases[0].width).toBe(0);
    expect(createdCanvases[0].height).toBe(0);

    dataUrlSpy.mockImplementationOnce(() => { throw new Error('encode_boom'); });
    expect(() => rasterizeVectorImageForEnlarge(img, 24, 24)).toThrow('encode_boom');
    expect(createdCanvases).toHaveLength(2);
    expect(createdCanvases[1].width).toBe(0);
    expect(createdCanvases[1].height).toBe(0);
  } finally {
    createSpy.mockRestore();
    ctxSpy.mockRestore();
    dataUrlSpy.mockRestore();
  }

  const onLoadStateChange = vi.fn();
  const t = translator('en');
  const { unmount } = render(
    <ClipboardImageDataPreview
      imageData={{ kind: 'imageData', sourceKind: 'data-uri', format: 'PNG', extension: 'png' }}
      src="data:image/png;base64,iVBORw0KGgo="
      onLoadStateChange={onLoadStateChange}
      t={t}
    />,
  );
  const previewImg = screen.getByRole('img', { name: 'PNG Preview' });
  Object.defineProperties(previewImg, {
    naturalWidth: { value: 10_000, configurable: true },
    naturalHeight: { value: 7_000, configurable: true },
  });
  fireEvent.load(previewImg);
  expect(await screen.findByText('Unable to preview this image data')).toBeTruthy();
  expect(onLoadStateChange).toHaveBeenLastCalledWith('error');
  expect(previewImg.getAttribute('src')).toBeNull();
  unmount();
});

it('ignores clipboard_link_preview_updated with mismatched originUrl without poisoning cache', async () => {
  const url = 'https://example.test/url-b';
  const raw = `\u200b${' '.repeat(PREVIEW_MAX_PARAGRAPH_BYTES)}${url}\u0085\u2060`;
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    textSubtype: 'link',
    text: raw,
    characterCount: raw.length,
    files: [],
  };
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation((name: string, args?: unknown) => {
    if (name === 'clipboard_link_preview_get') {
      return Promise.resolve({
        title: 'URL B',
        imageUrl: null,
        finalUrl: null,
        imagePending: true,
      });
    }
    return baseInvoke(name, args);
  });

  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
  await mount('clipboard');

  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(calls('clipboard_link_preview_get')).toHaveLength(1));
  await waitFor(() => expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('URL B'));

  // Mismatched originUrl from an older URL A must be ignored and never cached under URL B.
  await emit('clipboard_link_preview_updated', {
    recordId: 'first',
    originUrl: 'https://example.test/url-a',
    title: 'Stale URL A',
    imageUrl: 'nami-media://localhost/link-preview/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa?v=1',
    finalUrl: 'https://stale.test/a',
  });
  expect(detail.querySelector('.clipboard-link-preview-stage')).toBeNull();
  expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('URL B');
  expect(getCachedDetailLinkPreview('0:first:https://example.test/url-b')).toBeUndefined();

  // Matching originUrl updates and caches normally.
  const matchedImg = 'nami-media://localhost/link-preview/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb?v=2';
  await emit('clipboard_link_preview_updated', {
    recordId: 'first',
    originUrl: raw,
    title: 'URL B Final',
    imageUrl: matchedImg,
    finalUrl: 'https://example.test/url-b/final',
  });
  await waitFor(() => expect(detail.querySelector<HTMLImageElement>('.clipboard-link-preview-image')?.getAttribute('src')).toBe(matchedImg));
  expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('URL B Final');
  expect(getCachedDetailLinkPreview(`0:first:${url}`)?.title).toBe('URL B Final');
  expect(getCachedDetailLinkPreview(`0:first:${raw}`)).toBeUndefined();
});

it('clears stale openTargetKind on text edit, resets same-length card state via editRevision, and avoids duplicate recognizeClipboardText in Decoded tab', async () => {
  const urlA = 'https://example.test/aaa';
  const urlB = 'https://example.test/bbb';
  expect(urlA.length).toBe(urlB.length);
  records[1] = {
    ...first(),
    id: 'first',
    kind: 'text',
    title: 'Link note',
    textSubtype: 'link',
    text: urlA,
    characterCount: urlA.length,
    openTargetKind: 'link',
    files: [],
  };
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_open_target') {
      return records[1].text.startsWith('https://') ? 'link' : null;
    }
    if (name === 'clipboard_record_update' && (args as { action?: string })?.action === 'edit') {
      const text = (args as { text?: string }).text;
      if (text !== undefined) {
        records[1].openTargetKind = undefined;
      }
    }
    if (name === 'clipboard_text_copy') return null;
    return baseInvoke(name, args);
  });

  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;
  await mount('clipboard');

  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(within(detail).getByRole('button', { name: 'Open Link' })).toBeTruthy());

  // Copy Link marks ClipboardUrlCard button as copied.
  const copyLinkBtn = within(detail).getByRole('button', { name: 'Copy Link' });
  fireEvent.click(copyLinkBtn);
  await waitFor(() => expect(copyLinkBtn.classList.contains('record-copied')).toBe(true));

  // Edit to a different URL of identical length -> editRevision resets child card copied state.
  fireEvent.click(within(detail).getByRole('button', { name: 'Note' }));
  const textBox = await screen.findByRole<HTMLTextAreaElement>('textbox', { name: 'Content' });
  fireEvent.change(textBox, { target: { value: urlB } });
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(detail.querySelector('.clipboard-smart-url .clipboard-detail-text')?.textContent).toBe(urlB));
  await waitFor(() => expect(within(detail).getByRole('button', { name: 'Copy Link' }).classList.contains('record-copied')).toBe(false));
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Note' })).toBeNull());

  // Edit link to plain text -> stale openTargetKind is cleared immediately and Open Link button disappears.
  fireEvent.click(within(detail).getByRole('button', { name: 'Note' }));
  const plainBox = await screen.findByRole<HTMLTextAreaElement>('textbox', { name: 'Content' });
  fireEvent.change(plainBox, { target: { value: 'plain text without link' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('plain text without link'));
  expect(within(detail).queryByRole('button', { name: 'Open Link' })).toBeNull();
  expect(calls('clipboard_open_target').length).toBeGreaterThanOrEqual(1);
});

it('uses localImageVersion in palette cache key so same-size mtimeMs changes re-extract palette', async () => {
  let fillRgb: [number, number, number] = [255, 0, 0];
  const getContext = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(() => {
    const data = new Uint8ClampedArray(48 * 48 * 4);
    for (let i = 0; i < data.length; i += 4) {
      data[i] = fillRgb[0];
      data[i + 1] = fillRgb[1];
      data[i + 2] = fillRgb[2];
      data[i + 3] = 255;
    }
    return {
      drawImage: vi.fn(),
      getImageData: vi.fn(() => ({ data })),
    } as unknown as CanvasRenderingContext2D;
  });

  try {
    records = [
      {
        ...first(),
        id: 'first',
        kind: 'files',
        text: JSON.stringify(['/tmp/same-size.png']),
        width: 48,
        height: 48,
        size: 512_000,
        characterCount: null,
        files: [{
          path: '/tmp/same-size.png',
          name: 'same-size.png',
          exists: true,
          isDir: false,
          isImage: true,
          previewable: true,
          mtimeMs: 1000,
          iconDataUrl: null,
        }],
      },
      { ...first(), id: 'second', kind: 'text', text: 'Plain text', files: [] },
    ];
    bridge.snapshot.window.clipboardVisible = true;
    bridge.snapshot.window.clipboardDetailVisible = true;
    bridge.snapshot.window.clipboardDetailId = 'first';
    bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;

    await mount('clipboard');
    const firstImg = await waitFor(() => {
      const node = pane().querySelector<HTMLImageElement>('.clipboard-image-preview img');
      expect(node).toBeTruthy();
      return node!;
    });
    Object.defineProperties(firstImg, { naturalWidth: { value: 48, configurable: true }, naturalHeight: { value: 48, configurable: true } });
    fireEvent.load(firstImg);
    await waitFor(() => expect(pane().querySelector('.clipboard-palette-hex')?.textContent).toBe('#FF0000'));

    // Switch away, update mtimeMs (with identical byte size), and switch back without explicit cache invalidation.
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'second' });
    await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('Plain text'));

    fillRgb = [0, 255, 0];
    records[0] = {
      ...records[0],
      size: 512_000,
      files: [{ ...records[0].files[0], mtimeMs: 2000 }],
    };

    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'first' });
    const updatedImg = await waitFor(() => {
      const node = pane().querySelector<HTMLImageElement>('.clipboard-image-preview img');
      expect(node?.getAttribute('src')).toContain('v=2000');
      return node!;
    });
    Object.defineProperties(updatedImg, { naturalWidth: { value: 48, configurable: true }, naturalHeight: { value: 48, configurable: true } });
    fireEvent.load(updatedImg);
    await waitFor(() => expect(pane().querySelector('.clipboard-palette-hex')?.textContent).toBe('#00FF00'));
  } finally {
    getContext.mockRestore();
  }
});

it('retains image file palette across detail collapse/re-expand and recovers on synchronous warm image complete after cache invalidation', async () => {
  let fillRgb: [number, number, number] = [255, 0, 0];
  let getContextCalls = 0;
  const getContext = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(() => {
    getContextCalls += 1;
    const data = new Uint8ClampedArray(48 * 48 * 4);
    for (let i = 0; i < data.length; i += 4) {
      data[i] = fillRgb[0];
      data[i + 1] = fillRgb[1];
      data[i + 2] = fillRgb[2];
      data[i + 3] = 255;
    }
    return {
      drawImage: vi.fn(),
      getImageData: vi.fn(() => ({ data })),
    } as unknown as CanvasRenderingContext2D;
  });

  const completeDesc = Object.getOwnPropertyDescriptor(HTMLImageElement.prototype, 'complete');
  const naturalWidthDesc = Object.getOwnPropertyDescriptor(HTMLImageElement.prototype, 'naturalWidth');
  const naturalHeightDesc = Object.getOwnPropertyDescriptor(HTMLImageElement.prototype, 'naturalHeight');
  let forceWarmComplete = false;

  Object.defineProperty(HTMLImageElement.prototype, 'complete', {
    configurable: true,
    get() {
      if (forceWarmComplete && this.getAttribute('src')) return true;
      return completeDesc?.get ? completeDesc.get.call(this) : false;
    },
  });
  Object.defineProperty(HTMLImageElement.prototype, 'naturalWidth', {
    configurable: true,
    get() {
      if (forceWarmComplete && this.getAttribute('src')) return 48;
      return naturalWidthDesc?.get ? naturalWidthDesc.get.call(this) : 0;
    },
  });
  Object.defineProperty(HTMLImageElement.prototype, 'naturalHeight', {
    configurable: true,
    get() {
      if (forceWarmComplete && this.getAttribute('src')) return 48;
      return naturalHeightDesc?.get ? naturalHeightDesc.get.call(this) : 0;
    },
  });

  try {
    records = [
      {
        ...first(),
        id: 'first',
        kind: 'files',
        text: JSON.stringify(['/tmp/cached-photo.png']),
        width: 48,
        height: 48,
        size: 128_000,
        characterCount: null,
        files: [{
          path: '/tmp/cached-photo.png',
          name: 'cached-photo.png',
          exists: true,
          isDir: false,
          isImage: true,
          previewable: true,
          mtimeMs: 5001,
          iconDataUrl: null,
        }],
      },
    ];
    bridge.snapshot.window.clipboardVisible = true;
    bridge.snapshot.window.clipboardDetailVisible = true;
    bridge.snapshot.window.clipboardDetailId = 'first';
    bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;

    await mount('clipboard');
    const firstImg = await waitFor(() => {
      const node = pane().querySelector<HTMLImageElement>('.clipboard-image-preview img');
      expect(node).toBeTruthy();
      return node!;
    });
    Object.defineProperties(firstImg, { naturalWidth: { value: 48, configurable: true }, naturalHeight: { value: 48, configurable: true } });
    fireEvent.load(firstImg);
    await waitFor(() => expect(pane().querySelector('.clipboard-palette-hex')?.textContent).toBe('#FF0000'));
    expect(getContextCalls).toBe(1);

    // 1. Collapse and re-expand detail panel: palette stays cached without re-extracting.
    forceWarmComplete = true;
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailVisible: false, rightExtent: 0 });
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailVisible: true, rightExtent: bridge.snapshot.window.clipboardDetailWidth });
    await waitFor(() => expect(pane().querySelector('.clipboard-palette-hex')?.textContent).toBe('#FF0000'));
    expect(pane().querySelector('.clipboard-smart-palette[data-placeholder="true"]')).toBeNull();
    expect(getContextCalls).toBe(1);

    // 2. Even after explicit cache clear while warmImageUrls + WebKit memory cache report img.complete synchronously
    //    in ImagePreview's useLayoutEffect, re-expanding must re-extract and never stick on placeholder skeletons.
    fillRgb = [0, 255, 0];
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailVisible: false, rightExtent: 0 });
    await emit('clipboard_cache_cleared', null);
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailVisible: true, rightExtent: bridge.snapshot.window.clipboardDetailWidth });
    await waitFor(() => expect(pane().querySelector('.clipboard-palette-hex')?.textContent).toBe('#00FF00'));
    expect(pane().querySelector('.clipboard-smart-palette[data-placeholder="true"]')).toBeNull();
  } finally {
    getContext.mockRestore();
    if (completeDesc) Object.defineProperty(HTMLImageElement.prototype, 'complete', completeDesc);
    if (naturalWidthDesc) Object.defineProperty(HTMLImageElement.prototype, 'naturalWidth', naturalWidthDesc);
    if (naturalHeightDesc) Object.defineProperty(HTMLImageElement.prototype, 'naturalHeight', naturalHeightDesc);
  }
});

it('applies loadDelayMs during rapid switching across stored kind=image records and suppresses stale error toasts after switching', async () => {
  const nowSpy = vi.spyOn(performance, 'now');
  let nowMs = 1000;
  nowSpy.mockImplementation(() => nowMs);

  let rejectCopy!: (error: Error) => void;
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation((name: string, args?: unknown) => {
    if (name === 'clipboard_record_copy') {
      return new Promise((_, reject) => { rejectCopy = reject; });
    }
    return baseInvoke(name, args);
  });

  try {
    records = [
      { ...first(), id: 'first', kind: 'image', text: '', width: 800, height: 600, size: 100_000, files: [] },
      { ...first(), id: 'img-2', kind: 'image', text: '', width: 800, height: 600, size: 100_000, files: [] },
      { ...first(), id: 'img-3', kind: 'image', text: '', width: 800, height: 600, size: 100_000, files: [] },
    ];
    bridge.snapshot.window.clipboardVisible = true;
    bridge.snapshot.window.clipboardDetailVisible = true;
    bridge.snapshot.window.clipboardDetailId = 'first';
    const rendered = direct();

    // Initial image loads immediately (0ms).
    await waitFor(() => expect(pane().querySelector('.clipboard-image-preview img')?.getAttribute('src')).toContain('/image/first?'));

    // Rapid switches across stored kind='image' records apply 70ms loadDelayMs.
    nowMs += 30;
    rendered.rerender(
      <ClipboardDetail
        snapshot={{ ...bridge.snapshot, window: { ...bridge.snapshot.window, clipboardDetailId: 'img-2' } }}
        native
        t={translator('en')}
        command={async (name, args) => { await bridge.invoke(name, args); }}
        activity={() => {}}
      />,
    );
    await waitFor(() => expect(pane().getAttribute('data-switching')).toBeNull());
    expect(pane().querySelector('.clipboard-image-preview img')).toBeNull();

    nowMs += 30;
    rendered.rerender(
      <ClipboardDetail
        snapshot={{ ...bridge.snapshot, window: { ...bridge.snapshot.window, clipboardDetailId: 'img-3' } }}
        native
        t={translator('en')}
        command={async (name, args) => { await bridge.invoke(name, args); }}
        activity={() => {}}
      />,
    );
    await waitFor(() => expect(pane().getAttribute('data-switching')).toBeNull());
    expect(pane().querySelector('.clipboard-image-preview img')).toBeNull();

    // Resting on img-3 eventually mounts its <img> after the dwell delay.
    await waitFor(() => expect(pane().querySelector('.clipboard-image-preview img')?.getAttribute('src')).toContain('/image/img-3?'), { timeout: 1000 });

    // Trigger copy on img-3, switch away to first, then reject copy -> no stale copyFailed feedback toast.
    const feedbackEvents: unknown[] = [];
    const onFeedback = (event: Event) => {
      feedbackEvents.push((event as CustomEvent).detail);
    };
    window.addEventListener('nami:clipboard-feedback', onFeedback);
    try {
      fireEvent.click(within(pane()).getByRole('button', { name: 'Copy' }));
      nowMs += 200;
      rendered.rerender(
        <ClipboardDetail
          snapshot={{ ...bridge.snapshot, window: { ...bridge.snapshot.window, clipboardDetailId: 'first' } }}
          native
          t={translator('en')}
          command={async (name, args) => { await bridge.invoke(name, args); }}
          activity={() => {}}
        />,
      );
      await act(async () => {
        rejectCopy(new Error('copy failed late'));
        await Promise.resolve();
      });
      expect(feedbackEvents).toEqual([]);
    } finally {
      window.removeEventListener('nami:clipboard-feedback', onFeedback);
    }
  } finally {
    nowSpy.mockRestore();
  }
});

it('unifies detail monospace code styling, preview radii/tables, translate metadata height, toolbar alignment, and storage bar radius', () => {
  const clipboardCss = readFileSync('src/clipboard/clipboard.css', 'utf8');
  const stylesCss = readFileSync('src/styles.css', 'utf8');
  const settingsCss = readFileSync('src/settings/settings.css', 'utf8');

  expect(clipboardCss).toContain('.clipboard-detail-text[data-content-kind=code],');
  expect(clipboardCss).toContain('.clipboard-detail[data-translate-view=true] .clipboard-detail-metadata { min-height: calc(10px + 16px * 3 + 5px * 2); }');
  expect(clipboardCss).toMatch(/\.clipboard-link-preview-stage\s*\{[^}]*border-radius:\s*10px;/);
  expect(clipboardCss).toMatch(/\.clipboard-link-preview-image\s*\{[^}]*border-radius:\s*10px;/);
  expect(clipboardCss).toMatch(/\.clipboard-md-code-block\s*\{[^}]*border-radius:\s*8px;/);
  expect(clipboardCss).toMatch(/\.clipboard-md-table-wrap\s*\{[^}]*border-radius:\s*8px;[^}]*background:\s*hsl\(var\(--foreground\)\s*\/\s*\.02\);/);
  expect(clipboardCss).toMatch(/\.clipboard-md-table tbody tr:nth-child\(even\) td\s*\{\s*background:\s*hsl\(var\(--foreground\)\s*\/\s*\.018\);/);
  expect(clipboardCss).toMatch(/\.clipboard-curl-preview\s*\{\s*gap:\s*8px;\s*\}/);

  expect(stylesCss).toMatch(/\.translation-detail-toolbar\s*\{[^}]*padding:\s*10px 10px 0 10px;/);
  expect(stylesCss).toMatch(/\.history-row\s*\{\s*position:\s*relative;/);
  expect(stylesCss).not.toContain("'Segoe UI'");
  expect(settingsCss).toMatch(/\.storage-usage-bar\s*\{[^}]*height:\s*11px;[^}]*border-radius:\s*999px;/);

  expect(clipboardCss).toContain('.clipboard-dialog-title-danger');
  expect(clipboardCss).toMatch(/\.clipboard-delete-confirm\s*\{[^}]*width:\s*min\(312px,/);
  expect(clipboardCss).toMatch(/\.bookmark-group-dialog\s*\{[^}]*width:\s*min\(312px,/);
  expect(clipboardCss).toMatch(/\.bookmark-delete-dialog\s*\{[^}]*width:\s*min\(312px,/);
  expect(clipboardCss).toMatch(/\.clipboard-smart-code\s*\{[^}]*border-radius:\s*6px;[^}]*border:\s*1px solid hsl\(var\(--foreground\)\s*\/\s*\.07\);/);
  expect(clipboardCss).toMatch(/\.clipboard-curl-headers-toggle\s*\{[^}]*font-size:\s*11px;/);
  expect(clipboardCss).toMatch(/\.bookmark-picker-option\s*\{[^}]*min-height:\s*29px;[^}]*font-size:\s*12px;/);
  expect(stylesCss).toMatch(/\.language-popover\s*\{[^}]*animation:\s*record-menu-in 120ms cubic-bezier\(\.2,\s*\.9,\s*\.3,\s*1\);/);
  expect(stylesCss).toMatch(/\.result-error button,\s*\.translation-status button\s*\{[^}]*min-height:\s*26px;/);

  const styleTag = document.createElement('style');
  styleTag.textContent = `${stylesCss}\n${clipboardCss}`;
  const host = document.createElement('div');
  host.className = 'clipboard-delete-confirm bookmark-dialog';
  host.innerHTML = [
    '<strong class="bookmark-dialog-title"><span class="bookmark-dialog-title-icon clipboard-dialog-title-danger"></span><span>Delete Bookmark?</span></strong>',
    '<p class="dialog-body">Description</p>',
    '<p class="bookmark-dialog-error">Invalid name</p>',
    '<div class="clipboard-curl-headers-heading"><span class="clipboard-smart-jwt-section-label">Headers</span><span class="clipboard-curl-count">3</span></div>',
  ].join('');
  document.head.appendChild(styleTag);
  document.body.appendChild(host);
  try {
    const titleEl = host.querySelector<HTMLElement>('.bookmark-dialog-title')!;
    const titleStyle = window.getComputedStyle(titleEl);
    expect(titleStyle.display).toBe('flex');
    expect(titleStyle.alignItems).toBe('center');
    expect(titleStyle.columnGap || titleStyle.gap).toBe('7px');
    expect(titleStyle.lineHeight).toBe('17.55px');

    const bodyStyle = window.getComputedStyle(host.querySelector<HTMLElement>('p.dialog-body')!);
    const errorStyle = window.getComputedStyle(host.querySelector<HTMLElement>('p.bookmark-dialog-error')!);
    expect(bodyStyle.fontSize).toBe('12px');
    expect(bodyStyle.marginTop).toBe('6px');
    expect(errorStyle.fontSize).toBe('11.5px');
    expect(errorStyle.marginTop).toBe('5px');
    expect(clipboardCss).toMatch(/\.clipboard-delete-confirm p\.bookmark-dialog-error,\s*\.bookmark-dialog-error\s*\{[^}]*color:\s*hsl\(var\(--destructive-text\)\);/);

    const curlHeadingStyle = window.getComputedStyle(host.querySelector<HTMLElement>('.clipboard-curl-headers-heading')!);
    expect(curlHeadingStyle.display).toBe('inline-flex');
    expect(curlHeadingStyle.alignItems).toBe('center');
    expect(curlHeadingStyle.columnGap || curlHeadingStyle.gap).toBe('6px');
    expect(curlHeadingStyle.minHeight).toBe('24px');
  } finally {
    host.remove();
    styleTag.remove();
  }
});

describe('detail link preview lifecycle', () => {
  const url = 'https://docs.example.org/page';
  const target = { active: true, native: true, linkPreviewEnabled: true, isHttpLinkRecord: true, currentId: 'first', trimmedText: url, translateActive: false };
  const preview = { title: 'Page', imageUrl: null };
  const getCommand = 'clipboard_link_preview_get';
  const cancelCommand = 'clipboard_link_preview_cancel';
  const minute = 60_000;

  const advance = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
  function mockPreview(respond: () => unknown) {
    const original = bridge.invoke.getMockImplementation()!;
    bridge.invoke.mockImplementation(async (name, args) => name === getCommand ? respond() : original(name, args));
  }
  function requestId() {
    return (calls(getCommand).at(-1)?.[1] as { requestId?: number })?.requestId;
  }
  afterEach(() => vi.useRealTimers());

  it('coalesces rapid link switches before sending extra preview reads', async () => {
    vi.useFakeTimers();
    mockPreview(() => preview);
    const { rerender } = renderHook(useDetailLinkPreview, { initialProps: target });
    await advance(5);
    expect(calls(getCommand)).toHaveLength(1);
    for (const currentId of ['skip-a', 'skip-b', 'last']) {
      rerender({ ...target, currentId });
      await advance(8);
    }
    await advance(100);
    expect(calls(getCommand).map(([, args]) => (args as {recordId: string}).recordId)).toEqual(['first', 'last']);
  });

  it('leaves zero-TTL results uncached and rejects an old request event when reopening the same URL', async () => {
    vi.useFakeTimers();
    mockPreview(() => ({ ...preview, cacheTtlSecs: 0 }));
    const { result, rerender } = renderHook(useDetailLinkPreview, { initialProps: target });
    await advance(200);
    const oldId = requestId();
    expect(result.current.activeLinkPreviewTitle).toBe('Page');
    expect(getCachedDetailLinkPreview(result.current.linkPreviewKey!)).toBeUndefined();

    rerender({ ...target, active: false });
    rerender(target);
    await advance(200);
    expect(calls(getCommand)).toHaveLength(2);
    const currentId = requestId();
    expect(currentId).toEqual(expect.any(Number));
    expect(currentId).not.toBe(oldId);
    await emit('clipboard_link_preview_updated', { recordId: 'first', originUrl: url, requestId: oldId, title: 'Stale', imageUrl: '/stale' });
    expect(result.current.activeLinkPreviewTitle).toBe('Page');
    await emit('clipboard_link_preview_updated', { recordId: 'first', originUrl: url, requestId: currentId, title: 'Updated', imageUrl: '/new', cacheTtlSecs: 2 });
    expect(result.current.activeLinkPreviewImage).toBe('/new');

    rerender({ ...target, active: false });
    rerender(target);
    await advance(200);
    expect(calls(getCommand)).toHaveLength(2);
    rerender({ ...target, active: false });
    await advance(2_000);
    rerender(target);
    await advance(200);
    expect(calls(getCommand)).toHaveLength(3);
  });

  it('reuses the detail cache across hibernation and observes a cache clear while the pane is unmounted', async () => {
    records[1] = { ...first(), text: url, textSubtype: 'link', characterCount: url.length };
    mockPreview(() => ({ ...preview, cacheTtlSecs: 86_400 }));
    const openState = {
      ...bridge.snapshot.window, clipboardVisible: true, clipboardDetailVisible: true,
      clipboardDetailId: 'first', rightExtent: bridge.snapshot.window.clipboardDetailWidth,
    };
    bridge.snapshot.window = openState;
    await mount('clipboard');
    await waitFor(() => expect(pane().textContent).toContain('Page'));
    expect(calls(getCommand)).toHaveLength(1);
    vi.useFakeTimers();

    await emit('window_state', { ...openState, clipboardDetailVisible: false, rightExtent: 0 });
    await advance(3_100);
    expect(screen.queryByRole('region', { name: 'Clipboard preview' })).toBeNull();
    await emit('window_state', openState);
    await advance(200);
    expect(pane().textContent).toContain('Page');
    expect(calls(getCommand)).toHaveLength(1);

    await emit('window_state', { ...openState, clipboardDetailVisible: false, rightExtent: 0 });
    await advance(3_100);
    await emit('clipboard_cache_cleared', null);
    await emit('window_state', openState);
    await advance(200);
    expect(calls(getCommand)).toHaveLength(2);
    expect(pane().textContent).toContain('Page');
  });

  it('keeps an update delivered before the initial IPC reply and evicts the result after one day', async () => {
    vi.useFakeTimers();
    let finish!: (value: unknown) => void;
    mockPreview(() => new Promise((resolve) => { finish = resolve; }));
    const { result, rerender } = renderHook(useDetailLinkPreview, { initialProps: target });
    await advance(200);
    await emit('clipboard_link_preview_updated', {
      recordId: 'first', originUrl: url, requestId: requestId(), ...preview, imageUrl: '/cover',
    });
    await act(async () => finish({ ...preview, imagePending: true }));
    expect(result.current.activeLinkPreviewImage).toBe('/cover');
    expect(result.current.linkPreviewLoading).toBe(false);
    const key = result.current.linkPreviewKey!;
    rerender({ ...target, active: false });
    await advance(24 * 60 * minute - 1);
    expect(getCachedDetailLinkPreview(key)?.imageUrl).toBe('/cover');
    await advance(1);
    expect(getCachedDetailLinkPreview(key)).toBeUndefined();
  });

  it('cancels a stalled first stage at 12 seconds and caches its failure for three minutes', async () => {
    vi.useFakeTimers();
    mockPreview(() => new Promise(() => {}));
    const { result, rerender } = renderHook(useDetailLinkPreview, { initialProps: target });
    await advance(200);
    const id = requestId();
    expect(result.current.linkPreviewLoading).toBe(true);
    await advance(12_000);
    expect(result.current.linkPreviewLoading).toBe(false);
    expect(calls(cancelCommand).at(-1)?.[1]).toEqual({ requestId: id });

    rerender({ ...target, active: false });
    rerender(target);
    await advance(200);
    expect(calls(getCommand)).toHaveLength(1);
    rerender({ ...target, active: false });
    await advance(3 * minute);
    rerender(target);
    await advance(200);
    expect(calls(getCommand)).toHaveLength(2);
  });

  it('keeps a pending cover through 12 seconds and recovers when its image URL changes after an error', async () => {
    vi.useFakeTimers();
    mockPreview(() => ({ ...preview, imagePending: true }));
    const { result } = renderHook(useDetailLinkPreview, { initialProps: target });
    await advance(200);
    const id = requestId();
    await advance(12_000);
    expect(result.current.linkPreviewLoading).toBe(true);
    const update = { recordId: 'first', originUrl: url, requestId: id, ...preview };
    await emit('clipboard_link_preview_updated', { ...update, imageUrl: '/first' });
    const oldError = result.current.markLinkPreviewImageFailed;
    act(() => oldError());
    expect(result.current.activeLinkPreviewImage).toBeNull();
    await emit('clipboard_link_preview_updated', { ...update, imageUrl: '/second' });
    act(() => oldError());
    expect(result.current.activeLinkPreviewImage).toBe('/second');
    expect(result.current.linkPreviewLoading).toBe(false);
  });

  it('serves cached link previews synchronously on the very first render frame across rapid switches (with and without cover images)', async () => {
    clearDetailLinkPreviewCache();
    const urlA = 'https://www.npmjs.com/';
    const urlB = 'https://news.ycombinator.com/';
    const coverA = 'nami-media://localhost/link-preview/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa?v=1';
    putCachedDetailLinkPreview(`0:link-a:${urlA}`, { title: 'npm | Home', imageUrl: coverA, finalUrl: null, cacheTtlSecs: 3600 });
    putCachedDetailLinkPreview(`0:link-b:${urlB}`, { title: 'Hacker News', imageUrl: null, finalUrl: null, cacheTtlSecs: 3600 });

    const observed: Array<{ id: string | null; title: string | null; image: string | null }> = [];
    const { rerender } = renderHook(
      (props: Parameters<typeof useDetailLinkPreview>[0]) => {
        const value = useDetailLinkPreview(props);
        observed.push({ id: props.currentId, title: value.activeLinkPreviewTitle, image: value.activeLinkPreviewImage });
        return value;
      },
      { initialProps: { ...target, currentId: 'link-a', trimmedText: urlA } },
    );

    observed.length = 0;
    rerender({ ...target, currentId: 'link-b', trimmedText: urlB });
    // Switching to a cached text-only link must never emit an intermediate title=null bare-Link frame.
    expect(observed.filter((frame) => frame.id === 'link-b')).not.toHaveLength(0);
    expect(observed.filter((frame) => frame.id === 'link-b').every((frame) => frame.title === 'Hacker News' && frame.image === null)).toBe(true);

    observed.length = 0;
    rerender({ ...target, currentId: 'link-a', trimmedText: urlA });
    // Switching back to a cached link with a cover image must never emit an intermediate image=null / title=null frame.
    expect(observed.filter((frame) => frame.id === 'link-a')).not.toHaveLength(0);
    expect(observed.filter((frame) => frame.id === 'link-a').every((frame) => frame.title === 'npm | Home' && frame.image === coverA)).toBe(true);
    expect(calls(getCommand)).toHaveLength(0);
    clearDetailLinkPreviewCache();
  });

  it('uses disk-cached linkPreview returned by clipboard_record_detail immediately on first render without redundant IPC', async () => {
    clearDetailLinkPreviewCache();
    const urlNpm = 'https://www.npmjs.com/';
    const urlTextOnly = 'https://example.org/docs';
    const coverNpm = 'nami-media://localhost/link-preview/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb?v=2';
    records = [
      {
        ...first(),
        id: 'first',
        kind: 'text',
        textSubtype: 'link',
        text: urlNpm,
        characterCount: urlNpm.length,
        files: [],
      },
      {
        ...first(),
        id: 'second',
        kind: 'text',
        textSubtype: 'link',
        text: urlTextOnly,
        characterCount: urlTextOnly.length,
        files: [],
      },
    ];
    fetchDetail = async (id) => {
      const base = structuredClone(records.find((r) => r.id === id)!);
      if (id === 'first') {
        return {
          ...base,
          linkPreview: { title: 'npm | Home', imageUrl: coverNpm, finalUrl: null, imagePending: false, cacheTtlSecs: 3600 },
        } as ClipboardDetailData;
      }
      return {
        ...base,
        linkPreview: { title: 'Example Docs (Stale)', imageUrl: null, finalUrl: null, imagePending: false, cacheTtlSecs: 0, needsRefresh: true },
      } as ClipboardDetailData;
    };
    const original = bridge.invoke.getMockImplementation()!;
    let resolveStaleRefresh!: (value: unknown) => void;
    bridge.invoke.mockImplementation((name, args) => {
      if (name === getCommand) {
        return new Promise((resolve) => { resolveStaleRefresh = resolve; });
      }
      return original(name, args);
    });

    bridge.snapshot.window = {
      ...bridge.snapshot.window,
      clipboardVisible: true,
      clipboardDetailVisible: true,
      clipboardDetailId: 'first',
      rightExtent: bridge.snapshot.window.clipboardDetailWidth,
    };
    await mount('clipboard');
    const detail = await screen.findByRole('region', { name: 'Clipboard preview' });

    // Fresh disk-cached preview renders cover + title immediately without invoking clipboard_link_preview_get.
    await waitFor(() => expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('npm | Home'));
    expect(detail.querySelector<HTMLImageElement>('.clipboard-link-preview-image')?.getAttribute('src')).toBe(coverNpm);
    expect(calls(getCommand)).toHaveLength(0);

    // Stale disk-cached preview renders stale title immediately (no bare Link flash) while refreshing via IPC.
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'second' });
    await waitFor(() => expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('Example Docs (Stale)'));
    await waitFor(() => expect(calls(getCommand)).toHaveLength(1));
    await act(async () => resolveStaleRefresh({ title: 'Example Docs (Fresh)', imageUrl: null, finalUrl: null, cacheTtlSecs: 3600 }));
    await waitFor(() => expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('Example Docs (Fresh)'));

    // Clearing cache invalidates embedded detail.linkPreview and forces re-fetch on next reload.
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'first' });
    await waitFor(() => expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('npm | Home'));
    expect(calls(getCommand)).toHaveLength(1);
    await emit('clipboard_cache_cleared', null);
    await waitFor(() => expect(calls(getCommand)).toHaveLength(2));
    await act(async () => resolveStaleRefresh({ title: 'npm | Reloaded', imageUrl: null, finalUrl: null, cacheTtlSecs: 3600 }));
    await waitFor(() => expect(detail.querySelector('.clipboard-smart-url [data-meta="title"] .clipboard-smart-value')?.textContent).toBe('npm | Reloaded'));
    clearDetailLinkPreviewCache();
  });

  it('collapses cover image on error from synchronous cache hit and remembers cover dimensions in LinkPreviewCover', async () => {
    const { LinkPreviewCover } = await import('../../src/clipboard/LinkPreviewCover');
    clearDetailLinkPreviewCache();
    const coverUrl = 'nami-media://localhost/link-preview/cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc?v=1';
    putCachedDetailLinkPreview(`0:first:${url}`, { title: 'Cached', imageUrl: coverUrl, finalUrl: null, cacheTtlSecs: 3600 });

    const { result } = renderHook(useDetailLinkPreview, { initialProps: target });
    expect(result.current.activeLinkPreviewImage).toBe(coverUrl);
    act(() => result.current.markLinkPreviewImageFailed());
    expect(result.current.activeLinkPreviewImage).toBeNull();

    // First mount loads a 320x120 cover; remount reserves the remembered aspect ratio and max-height.
    const onError = vi.fn();
    const firstRender = render(<LinkPreviewCover src={coverUrl} alt="Cached" onError={onError} />);
    const firstImg = firstRender.container.querySelector<HTMLImageElement>('.clipboard-link-preview-image')!;
    Object.defineProperty(firstImg, 'naturalWidth', { value: 320, configurable: true });
    Object.defineProperty(firstImg, 'naturalHeight', { value: 120, configurable: true });
    fireEvent.load(firstImg);
    firstRender.unmount();

    const secondRender = render(<LinkPreviewCover src={coverUrl} alt="Cached" onError={onError} />);
    const stage = secondRender.container.querySelector<HTMLElement>('.clipboard-link-preview-stage')!;
    expect(stage.style.aspectRatio).toBe('320 / 120');
    expect(stage.style.maxHeight).toBe('120px');
    secondRender.unmount();

    clearDetailLinkPreviewCache();
    const afterClear = render(<LinkPreviewCover src={coverUrl} alt="Cached" onError={onError} />);
    const clearedStage = afterClear.container.querySelector<HTMLElement>('.clipboard-link-preview-stage')!;
    expect(clearedStage.style.aspectRatio).toBe('');
    expect(clearedStage.style.maxHeight).toBe('');
    afterClear.unmount();
  });
});

it('renders access-denied files without missing strikethrough, styles the right-aligned red denied badge, maps denied feedback, and verifies real computed CSS', async () => {
  const { ClipboardFilesCard } = await import('../../src/clipboard/ClipboardSmartDetail');
  const { ClipboardFeedbackToast } = await import('../../src/clipboard/ClipboardFeedbackToast');
  const { FileList } = await import('../../src/clipboard/ClipboardMedia');
  const { resolveCopyFeedbackKind, resolvePasteFeedbackKind } = await import('../../src/clipboard/clipboardFeedback');
  const { isClipboardFileDeniedError, resolveClipboardFileErrorFeedback } = await import('../../src/clipboard/openTarget');
  const { FILE_TEXT_PREVIEW_ERROR_KEYS } = await import('../../src/clipboard/detailViewDescriptors');
  const { translator } = await import('../../src/shared/i18n');

  expect(resolveCopyFeedbackKind({ status: 'failed', copyStatus: 'not_written', code: 'clipboard_file_denied' })).toBe('copyFileDenied');
  expect(resolvePasteFeedbackKind({ status: 'failed', copyStatus: 'not_written', code: 'clipboard_file_denied' }, true)).toBe('copyFileDenied');
  expect(resolvePasteFeedbackKind({ status: 'failed', copyStatus: 'not_written', code: 'permission_required' }, true)).toBe('pastePermissionRequired');
  expect(isClipboardFileDeniedError('clipboard_file_denied')).toBe(true);
  expect(resolveClipboardFileErrorFeedback('clipboard_file_denied')).toBe('copyFileDenied');
  expect(FILE_TEXT_PREVIEW_ERROR_KEYS.denied).toBe('clipboardFileContentDenied');

  const macPermToast = render(
    <ClipboardFeedbackToast
      notice={{ kind: 'pastePermissionRequired', seq: 1 }}
      t={translator('en')}
      accessibilityPermission={true}
      onExpired={() => {}}
    />,
  );
  expect(macPermToast.getByText('Accessibility permission required')).toBeTruthy();
  macPermToast.unmount();

  const winPermToast = render(
    <ClipboardFeedbackToast
      notice={{ kind: 'pastePermissionRequired', seq: 2 }}
      t={translator('en')}
      accessibilityPermission={false}
      onExpired={() => {}}
    />,
  );
  expect(winPermToast.getByText('Can’t paste into administrator window')).toBeTruthy();
  winPermToast.unmount();

  const deniedEntry = {
    name: 'Protected.pdf',
    path: '/Users/apple/Library/Mail/V10/Protected.pdf',
    exists: false,
    isDir: false,
    isImage: false,
    accessDenied: true,
    iconDataUrl: null,
  };
  const missingEntry = {
    name: 'Deleted.pdf',
    path: '/tmp/Deleted.pdf',
    exists: false,
    isDir: false,
    isImage: false,
    accessDenied: false,
    iconDataUrl: null,
  };

  const stylesCss = readFileSync('src/styles.css', 'utf8');
  const clipboardCss = readFileSync('src/clipboard/clipboard.css', 'utf8');
  expect(clipboardCss).not.toContain('.clipboard-smart-files-permission-banner');
  expect(clipboardCss).not.toContain('.clipboard-note-header[data-access-denied=true] .clipboard-note-title-text');
  expect(clipboardCss).not.toContain('.clipboard-note-header[data-access-denied=true] :is(.clipboard-row-truncate-start');

  const styleTag = document.createElement('style');
  styleTag.textContent = `${stylesCss}\n${clipboardCss}`;
  document.head.appendChild(styleTag);

  const { unmount } = render(
    <div>
      <div data-testid="list-denied">
        <FileList entries={[deniedEntry]} totalCount={1} />
      </div>
      <div data-testid="list-missing">
        <FileList entries={[missingEntry]} totalCount={1} />
      </div>
      <div data-testid="note-denied">
        <span className="clipboard-row-entry clipboard-note-header" data-access-denied="true">
          <span className="clipboard-row-entry-text clipboard-note-title-text">Protected Note</span>
        </span>
      </div>
      <div data-testid="note-normal">
        <span className="clipboard-row-entry clipboard-note-header">
          <span className="clipboard-row-entry-text clipboard-note-title-text">Normal Note</span>
        </span>
      </div>
      <ClipboardFilesCard
        entries={[deniedEntry]}
        totalCount={1}
        canCopy
        onCopy={vi.fn().mockResolvedValue(true)}
        onOpenFile={vi.fn()}
        openLabel="Open File"
        t={translator('zh-CN')}
      />
    </div>,
  );

  try {
    const listDeniedFile = screen.getByTestId('list-denied').querySelector<HTMLElement>('.clipboard-file')!;
    expect(listDeniedFile.dataset.missing).toBe('false');
    expect(listDeniedFile.dataset.accessDenied).toBe('true');
    const listDeniedName = screen.getByTestId('list-denied').querySelector<HTMLElement>('.clipboard-file-name-item')!;
    expect(listDeniedName.dataset.missing).toBeUndefined();
    expect(listDeniedName.dataset.accessDenied).toBe('true');
    expect(window.getComputedStyle(listDeniedName).textDecorationLine).not.toBe('line-through');

    const listMissingName = screen.getByTestId('list-missing').querySelector<HTMLElement>('.clipboard-file-name-item')!;
    expect(listMissingName.dataset.missing).toBe('true');
    expect(window.getComputedStyle(listMissingName).textDecorationLine).toBe('line-through');

    const deniedBadge = screen.getByText('无访问权限');
    expect(deniedBadge).toBeTruthy();
    expect(deniedBadge.classList.contains('clipboard-smart-badge-denied')).toBe(true);
    expect(clipboardCss).toContain('.clipboard-smart-badge-denied { color: var(--history-red, hsl(var(--destructive-text))); background: hsl(var(--destructive) / .14); }');
    expect(window.getComputedStyle(deniedBadge).marginTop).toBe('3px');
    expect(window.getComputedStyle(deniedBadge).marginLeft).toBe('auto');
    expect(deniedBadge.nextElementSibling).toBeNull();
    expect(document.querySelector('[data-action="open-file"]')).toBeNull();
    expect(document.querySelector('.clipboard-smart-files-permission-banner')).toBeNull();
    const noteDeniedTitle = screen.getByTestId('note-denied').querySelector<HTMLElement>('.clipboard-note-title-text')!;
    const noteNormalTitle = screen.getByTestId('note-normal').querySelector<HTMLElement>('.clipboard-note-title-text')!;
    expect(window.getComputedStyle(noteDeniedTitle).color).toBe(window.getComputedStyle(noteNormalTitle).color);
  } finally {
    unmount();
    styleTag.remove();
  }
});

it('supports manual OCR for single raster image files while excluding SVG, multi-file, and missing unindexed image files', async () => {
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation((name, args) => {
    if (name === 'clipboard_image_text_extract') {
      return Promise.resolve('File OCR Hello');
    }
    return baseInvoke(name, args);
  });

  bridge.snapshot.capabilities.imageOcr = true;
  const template = first();
  records = [
    template,
    {
      ...template,
      id: 'raster-file',
      kind: 'files',
      text: JSON.stringify(['/tmp/shot.png']),
      isImageFile: true,
      width: 120,
      height: 80,
      size: 2048,
      filesTotalCount: 1,
      hasExistingFile: true,
      imageIndexStatus: 'unindexed',
      files: [
        {
          path: '/tmp/shot.png',
          name: 'shot.png',
          exists: true,
          isDir: false,
          isImage: true,
          previewable: true,
          textPreviewable: false,
          accessDenied: false,
          iconDataUrl: null,
        },
      ],
    },
    {
      ...first(),
      id: 'svg-file',
      kind: 'files',
      text: JSON.stringify(['/tmp/icon.svg']),
      isImageFile: true,
      width: 64,
      height: 64,
      size: 512,
      filesTotalCount: 1,
      hasExistingFile: true,
      files: [
        {
          path: '/tmp/icon.svg',
          name: 'icon.svg',
          exists: true,
          isDir: false,
          isImage: true,
          previewable: true,
          textPreviewable: true,
          accessDenied: false,
          iconDataUrl: null,
        },
      ],
    },
    {
      ...first(),
      id: 'multi-files',
      kind: 'files',
      text: JSON.stringify(['/tmp/a.png', '/tmp/b.png']),
      isImageFile: false,
      filesTotalCount: 2,
      hasExistingFile: true,
      files: [
        { path: '/tmp/a.png', name: 'a.png', exists: true, isDir: false, isImage: true, previewable: true, textPreviewable: false, accessDenied: false, iconDataUrl: null },
        { path: '/tmp/b.png', name: 'b.png', exists: true, isDir: false, isImage: true, previewable: true, textPreviewable: false, accessDenied: false, iconDataUrl: null },
      ],
    },
    {
      ...first(),
      id: 'missing-unindexed',
      kind: 'files',
      text: JSON.stringify(['/tmp/missing-unindexed.png']),
      isImageFile: true,
      filesTotalCount: 1,
      hasExistingFile: false,
      imageIndexStatus: 'unindexed',
      files: [
        {
          path: '/tmp/missing-unindexed.png',
          name: 'missing-unindexed.png',
          exists: false,
          isDir: false,
          isImage: true,
          previewable: false,
          textPreviewable: false,
          accessDenied: false,
          iconDataUrl: null,
        },
      ],
    },
    {
      ...first(),
      id: 'missing-indexed',
      kind: 'files',
      text: JSON.stringify(['/tmp/missing-indexed.png']),
      isImageFile: true,
      filesTotalCount: 1,
      hasExistingFile: false,
      imageIndexStatus: 'indexed',
      ocrText: 'Persisted Missing OCR',
      files: [
        {
          path: '/tmp/missing-indexed.png',
          name: 'missing-indexed.png',
          exists: false,
          isDir: false,
          isImage: true,
          previewable: false,
          textPreviewable: false,
          accessDenied: false,
          iconDataUrl: null,
        },
      ],
    },
  ];

  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;

  await mount('clipboard');
  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'raster-file' });

  const imageTab = await within(detail).findByRole('tab', { name: 'Image' });
  const textTab = within(detail).getByRole('tab', { name: 'Text' });
  expect(imageTab.getAttribute('aria-selected')).toBe('true');

  fireEvent.click(textTab);
  await waitFor(() => expect(calls('clipboard_image_text_extract')).toEqual([['clipboard_image_text_extract', { recordId: 'raster-file' }]]));
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('File OCR Hello'));
  expect(detail.querySelector('[data-meta="characters"]')?.textContent).toContain('14');
  expect(detail.querySelector('[data-meta="count"]')).toBeNull();
  expect(detail.querySelector('[data-action="copy"] button:not(:disabled)')).toBeTruthy();
  expect(detail.querySelector('[data-action="paste"] button:not(:disabled)')).toBeTruthy();
  expect(detail.querySelector('[data-action="translate"] button:not(:disabled)')).toBeTruthy();

  // Single SVG renders image preview without Vision OCR Text tab.
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'svg-file' });
  await waitFor(() => expect(detail.querySelector('[data-meta="size"]')?.textContent).toContain('64 × 64'));
  expect(detail.querySelector('.clipboard-image-preview')).toBeTruthy();
  expect(within(detail).queryByRole('tab', { name: 'Text' })).toBeNull();

  // Multi-file PNG records do not show Vision OCR tab.
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'multi-files' });
  await waitFor(() => expect(detail.querySelector('[data-meta="count"]')?.textContent).toContain('2'));
  expect(within(detail).queryByRole('tab', { name: 'Text' })).toBeNull();

  // Missing unindexed single image file hides OCR tab.
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'missing-unindexed' });
  await waitFor(() => expect(detail.querySelector('[data-meta="count"]')?.textContent).toContain('1'));
  expect(within(detail).queryByRole('tab', { name: 'Text' })).toBeNull();

  // Missing single image file with persisted OCR text still allows viewing OCR text.
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'missing-indexed' });
  const missingTextTab = await within(detail).findByRole('tab', { name: 'Text' });
  fireEvent.click(missingTextTab);
  await waitFor(() => expect(detail.querySelector('.clipboard-detail-text')?.textContent).toBe('Persisted Missing OCR'));
});

it('shows specific OCR error messages without Retry for permanent limit, missing, and denied failures', async () => {
  let errorCode = 'ocr_image_limit';
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation((name, args) => {
    if (name === 'clipboard_image_text_extract') {
      return Promise.reject(errorCode);
    }
    return baseInvoke(name, args);
  });

  bridge.snapshot.capabilities.imageOcr = true;
  const template = first();
  const makeRasterFile = (id: string, filename: string) => ({
    ...template,
    id,
    kind: 'files' as const,
    text: JSON.stringify([`/tmp/${filename}`]),
    isImageFile: true,
    width: 7680,
    height: 4320,
    size: 10_000_000,
    filesTotalCount: 1,
    hasExistingFile: true,
    imageIndexStatus: 'unindexed' as const,
    files: [
      {
        path: `/tmp/${filename}`,
        name: filename,
        exists: true,
        isDir: false,
        isImage: true,
        previewable: true,
        textPreviewable: false,
        accessDenied: false,
        iconDataUrl: null,
      },
    ],
  });
  records = [
    template,
    makeRasterFile('limit-file', 'huge-8k.jpg'),
    makeRasterFile('missing-file', 'deleted.jpg'),
    makeRasterFile('denied-file', 'locked.jpg'),
    makeRasterFile('transient-file', 'timeout.jpg'),
  ];

  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;

  await mount('clipboard');
  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });

  for (const [id, code, message, expectRetry] of [
    ['limit-file', 'ocr_image_limit', 'Image exceeds text recognition size limit', false],
    ['missing-file', 'clipboard_file_missing', 'File not found', false],
    ['denied-file', 'clipboard_file_denied', 'File access denied', false],
    ['transient-file', 'ocr_timeout', 'Could not recognize image text', true],
  ] as const) {
    errorCode = code;
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: id });
    const textTab = await within(detail).findByRole('tab', { name: 'Text' });
    fireEvent.click(textTab);
    const alert = await within(detail).findByRole('alert');
    expect(alert.textContent).toContain(message);
    if (expectRetry) {
      expect(within(alert).getByRole('button', { name: 'Retry' })).toBeTruthy();
    } else {
      expect(within(alert).queryByRole('button', { name: 'Retry' })).toBeNull();
    }
  }
});

it('clears macOS dual-webview command-held hints immediately on detail modal shortcuts and ignores keyup inside modals', async () => {
  bridge.snapshot.capabilities.platform = 'macos';
  bridge.snapshot.capabilities.primaryModifier = 'meta';
  bridge.snapshot.capabilities.nativeHistory = true;
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;

  await mount('clipboard-detail');
  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(detail.textContent).toContain('Complete first text'));

  // Holding Meta in right pane forwards Meta keydown to clipboard list.
  fireEvent.keyDown(detail, { key: 'Meta', code: 'MetaLeft', metaKey: true });
  const forwarded = () => calls('clipboard_key_forward').map(([, args]) => (args as { event: { eventType: string; key: string; metaKey: boolean } }).event);
  expect(forwarded().at(-1)).toMatchObject({ eventType: 'keydown', key: 'Meta', metaKey: true });

  // Pressing ⌘N opens Note editor locally AND immediately sends Meta keyup before recordsEditorOpen echoes back.
  fireEvent.keyDown(detail, { key: 'n', code: 'KeyN', metaKey: true });
  expect(forwarded().at(-1)).toMatchObject({ eventType: 'keyup', key: 'Meta', metaKey: false });
  await screen.findByRole('dialog', { name: 'Note' });

  // Releasing a key while Meta is held inside the editor must NOT re-forward Meta keydown.
  const countBeforeKeyup = forwarded().length;
  fireEvent.keyUp(window, { key: 'a', code: 'KeyA', metaKey: true });
  expect(forwarded()).toHaveLength(countBeforeKeyup);
});

it('preserves detail cache and avoids refetching when clipboard_changed reports an unrelated or deleted recordId', async () => {
  records = [
    { ...first(), id: 'first', text: 'First detail' },
    { ...first(), id: 'second', text: 'Second detail' },
  ];
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;

  await mount('clipboard');
  await waitFor(() => expect(pane().querySelector('.clipboard-detail-text')?.textContent).toBe('First detail'));
  const detailLoadsBefore = calls('clipboard_record_detail').length;

  // Deleting an unrelated record must not wipe cached detail or trigger a reload for 'first'.
  await emit('clipboard_changed', { revision: 10, immediate: true, recordId: 'second', deleted: true });
  await act(async () => { await Promise.resolve(); });
  expect(calls('clipboard_record_detail')).toHaveLength(detailLoadsBefore);

  // Deleting the currently displayed record must not trigger a doomed refetch of the deleted record.
  await emit('clipboard_changed', { revision: 11, immediate: true, recordId: 'first', deleted: true });
  await act(async () => { await Promise.resolve(); });
  expect(calls('clipboard_record_detail')).toHaveLength(detailLoadsBefore);
});

it('clears Windows single-webview Ctrl quick-paste badges synchronously when opening a detail modal via Ctrl+N before recordsEditorOpen echoes back', async () => {
  bridge.snapshot.capabilities.platform = 'windows';
  bridge.snapshot.capabilities.primaryModifier = 'control';
  bridge.snapshot.capabilities.nativeHistory = false;
  bridge.snapshot.clipboardControls.shortcuts.note = { enabled: true, binding: { code: 'KeyN', modifiers: ['control'] } };
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;

  // Keep records_editor_set pending so snapshot.window.recordsEditorOpen stays false while modal opens.
  const original = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation((name, args) => (
    name === 'records_editor_set' ? new Promise(() => {}) : original(name, args)
  ));

  await mount('clipboard');
  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(detail.textContent).toContain('Complete first text'));

  const badges = () => document.querySelectorAll('.clipboard-quick-paste-hint');
  fireEvent.keyDown(detail, { key: 'Control', code: 'ControlLeft', ctrlKey: true });
  expect(badges()).toHaveLength(3);

  // Ctrl+N opens Note editor in the embedded detail pane and immediately clears list Ctrl badges.
  fireEvent.keyDown(detail, { key: 'n', code: 'KeyN', ctrlKey: true });
  expect(badges()).toHaveLength(0);
  await screen.findByRole('dialog', { name: 'Note' });
  expect(badges()).toHaveLength(0);
});

it('uses persisted imagePalette immediately without canvas sampling and persists freshly extracted palettes', async () => {
  const persistedWrites: Array<{ recordId: string; palette: string[] }> = [];
  const original = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name, args) => {
    if (name === 'clipboard_image_palette_set') {
      persistedWrites.push(args as { recordId: string; palette: string[] });
      return null;
    }
    return original(name, args);
  });

  const getContext = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(() => {
    const data = new Uint8ClampedArray(48 * 48 * 4);
    for (let i = 0; i < data.length; i += 4) {
      data[i] = 34;
      data[i + 1] = 197;
      data[i + 2] = 94;
      data[i + 3] = 255;
    }
    return {
      drawImage: vi.fn(),
      getImageData: vi.fn(() => ({ data })),
    } as unknown as CanvasRenderingContext2D;
  });

  try {
    const template = first();
    records = [
      template,
      {
        ...template,
        id: 'img-persisted',
        kind: 'image',
        text: '',
        width: 120,
        height: 80,
        size: 4096,
        imagePalette: ['#1E293B', '#38BDF8'],
        characterCount: null,
        files: [],
      },
      {
        ...template,
        id: 'img-fresh',
        kind: 'image',
        text: '',
        width: 48,
        height: 48,
        size: 1024,
        characterCount: null,
        files: [],
      },
      {
        ...template,
        id: 'img-canvas-error',
        kind: 'image',
        text: '',
        width: 48,
        height: 48,
        size: 1024,
        characterCount: null,
        files: [],
      },
      {
        ...template,
        id: 'img-race',
        kind: 'image',
        text: '',
        width: 48,
        height: 48,
        size: 1024,
        characterCount: null,
        files: [],
      },
    ];
    bridge.snapshot.window.clipboardVisible = true;
    bridge.snapshot.window.clipboardDetailVisible = true;
    bridge.snapshot.window.clipboardDetailId = 'first';
    bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;

    await mount('clipboard');
    const detail = await screen.findByRole('region', { name: 'Clipboard preview' });

    // Persisted palette renders immediately before <img> load and never samples canvas even after load.
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'img-persisted' });
    await waitFor(() => {
      const hexes = [...detail.querySelectorAll('.clipboard-palette-hex')].map((el) => el.textContent);
      expect(hexes).toEqual(['#1E293B', '#38BDF8']);
    });
    const persistedImg = await waitFor(() => {
      const node = detail.querySelector<HTMLImageElement>('.clipboard-image-preview img');
      expect(node).toBeTruthy();
      return node!;
    });
    Object.defineProperties(persistedImg, {
      complete: { value: true, configurable: true },
      naturalWidth: { value: 120, configurable: true },
      naturalHeight: { value: 80, configurable: true },
    });
    fireEvent.load(persistedImg);
    await new Promise((resolve) => window.setTimeout(resolve, 15));
    expect(getContext).not.toHaveBeenCalled();
    expect(persistedWrites).toHaveLength(0);

    // Fresh image without persisted palette samples canvas on load and persists via IPC.
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'img-fresh' });
    const img = await waitFor(() => {
      const node = detail.querySelector<HTMLImageElement>('.clipboard-image-preview img');
      expect(node).toBeTruthy();
      return node!;
    });
    Object.defineProperties(img, {
      complete: { value: true, configurable: true },
      naturalWidth: { value: 48, configurable: true },
      naturalHeight: { value: 48, configurable: true },
    });
    fireEvent.load(img);
    await waitFor(() => {
      expect(detail.querySelector('.clipboard-palette-hex')?.textContent).toBe('#22C55E');
    });
    await waitFor(() => {
      expect(persistedWrites).toEqual([{ recordId: 'img-fresh', palette: ['#22C55E'] }]);
    });

    // Transient canvas failure (empty extracted palette) must NOT persist [] to SQLite
    // and must NOT poison detailPaletteCache so a subsequent reopen retries cleanly.
    getContext.mockReturnValueOnce(null);
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'img-canvas-error' });
    const errorImg = await waitFor(() => {
      const node = detail.querySelector<HTMLImageElement>('.clipboard-image-preview img');
      expect(node).toBeTruthy();
      return node!;
    });
    Object.defineProperties(errorImg, {
      complete: { value: true, configurable: true },
      naturalWidth: { value: 48, configurable: true },
      naturalHeight: { value: 48, configurable: true },
    });
    fireEvent.load(errorImg);
    await waitFor(() => expect(getContext).toHaveBeenCalledTimes(2));
    await new Promise((resolve) => window.setTimeout(resolve, 15));
    expect(persistedWrites).toEqual([{ recordId: 'img-fresh', palette: ['#22C55E'] }]);

    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'first' });
    await waitFor(() => expect(detail.querySelector('.clipboard-image-preview img')).toBeNull());
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'img-canvas-error' });
    const retryImg = await waitFor(() => {
      const node = detail.querySelector<HTMLImageElement>('.clipboard-image-preview img');
      expect(node).toBeTruthy();
      return node!;
    });
    Object.defineProperties(retryImg, {
      complete: { value: true, configurable: true },
      naturalWidth: { value: 48, configurable: true },
      naturalHeight: { value: 48, configurable: true },
    });
    fireEvent.load(retryImg);
    await waitFor(() => {
      expect(detail.querySelector('.clipboard-palette-hex')?.textContent).toBe('#22C55E');
    });
    await waitFor(() => {
      expect(persistedWrites).toEqual([
        { recordId: 'img-fresh', palette: ['#22C55E'] },
        { recordId: 'img-canvas-error', palette: ['#22C55E'] },
      ]);
    });

    // Switching records before the deferred setTimeout(0) palette extraction fires cancels it.
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'img-race' });
    const raceImg = await waitFor(() => {
      const node = detail.querySelector<HTMLImageElement>('.clipboard-image-preview img');
      expect(node).toBeTruthy();
      return node!;
    });
    Object.defineProperties(raceImg, {
      complete: { value: true, configurable: true },
      naturalWidth: { value: 48, configurable: true },
      naturalHeight: { value: 48, configurable: true },
    });
    fireEvent.load(raceImg);
    await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'first' });
    await new Promise((resolve) => window.setTimeout(resolve, 20));
    expect(persistedWrites).toEqual([
      { recordId: 'img-fresh', palette: ['#22C55E'] },
      { recordId: 'img-canvas-error', palette: ['#22C55E'] },
    ]);
  } finally {
    getContext.mockRestore();
  }
});

it('handles batch deleted clipboard_changed recordIds by invalidating only deleted entries without reloading surviving detail', async () => {
  const template = first();
  records = [
    template,
    { ...template, id: 'keep-1', kind: 'text', text: 'Surviving detail body' },
    { ...template, id: 'del-1', kind: 'text', text: 'Deleted one' },
    { ...template, id: 'del-2', kind: 'text', text: 'Deleted two' },
  ];
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'first';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;

  await mount('clipboard');
  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'keep-1' });
  await waitFor(() => expect(detail.textContent).toContain('Surviving detail body'));

  // Warm cache for del-1 then return to keep-1.
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'del-1' });
  await waitFor(() => expect(detail.textContent).toContain('Deleted one'));
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'keep-1' });
  await waitFor(() => expect(detail.textContent).toContain('Surviving detail body'));

  const loadsBefore = calls('clipboard_record_detail').length;
  // Batch delete broadcast covering del-1 and del-2 must NOT reload keep-1 or wipe keep-1 cache.
  await emit('clipboard_changed', { revision: 42, immediate: true, recordIds: ['del-1', 'del-2'], deleted: true });
  await new Promise((resolve) => window.setTimeout(resolve, 15));
  expect(calls('clipboard_record_detail')).toHaveLength(loadsBefore);

  // Switching back to del-1 must fetch fresh (its cache entry was invalidated by recordIds).
  await emit('window_state', { ...bridge.snapshot.window, clipboardDetailId: 'del-1' });
  await waitFor(() => expect(calls('clipboard_record_detail').length).toBeGreaterThan(loadsBefore));
});

it('retains detail content, toolbar buttons, active smart tab, and metadata during collapse animation until rightExtent reaches zero', async () => {
  const template = first();
  records = [
    template,
    { ...template, id: 'json-rec', kind: 'text', text: '{"alpha":1,"beta":2}' },
  ];
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'json-rec';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;

  await mount('clipboard-detail');
  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(detail.textContent).toContain('"alpha"'));

  // Switch to Pretty tab before collapsing so we also verify derived view retention.
  const prettyTab = within(detail).getByRole('tab', { name: 'Pretty' });
  fireEvent.click(prettyTab);
  await waitFor(() => expect(prettyTab.getAttribute('aria-selected')).toBe('true'));
  expect(detail.querySelector('.clipboard-detail-metadata')).not.toBeNull();
  expect(detail.querySelector<HTMLButtonElement>('[data-action=copy] button')?.disabled).toBe(false);
  expect(detail.querySelector<HTMLButtonElement>('[data-action=pin] button')?.disabled).toBe(false);

  const detailLoadsBeforeCollapse = calls('clipboard_record_detail').length;

  // Start collapse animation: clipboardDetailVisible turns false while rightExtent is still > 0.
  await emit('window_state', {
    ...bridge.snapshot.window,
    clipboardVisible: true,
    clipboardDetailVisible: false,
    clipboardDetailId: 'json-rec',
    rightExtent: 360,
  });

  // Content, active formatted tab, enabled-styled toolbar buttons, and metadata stay intact
  // while the closing clip container is marked inert/aria-hidden to block mid-collapse clicks.
  expect(detail.closest('.translation-clip')?.hasAttribute('inert')).toBe(true);
  expect(detail.textContent).toContain('"alpha"');
  expect(within(detail).getByRole('tab', { name: 'Pretty', hidden: true }).getAttribute('aria-selected')).toBe('true');
  expect(detail.querySelector<HTMLButtonElement>('[data-action=copy] button')?.disabled).toBe(false);
  expect(detail.querySelector<HTMLButtonElement>('[data-action=delete] button')?.disabled).toBe(false);
  expect(detail.querySelector('.clipboard-detail-metadata')).not.toBeNull();
  expect(calls('clipboard_record_detail')).toHaveLength(detailLoadsBeforeCollapse);

  // Mid-collapse reversal back open keeps the same view intact without clearing.
  await emit('window_state', {
    ...bridge.snapshot.window,
    clipboardVisible: true,
    clipboardDetailVisible: true,
    clipboardDetailId: 'json-rec',
    rightExtent: 240,
  });
  expect(detail.textContent).toContain('"alpha"');
  expect(within(detail).getByRole('tab', { name: 'Pretty' }).getAttribute('aria-selected')).toBe('true');

  // Collapse to completion: stays visible mid-flight, clears cleanly once rightExtent settles to 0.
  await emit('window_state', {
    ...bridge.snapshot.window,
    clipboardVisible: true,
    clipboardDetailVisible: false,
    clipboardDetailId: 'json-rec',
    rightExtent: 120,
  });
  expect(detail.textContent).toContain('"alpha"');

  await emit('window_state', {
    ...bridge.snapshot.window,
    clipboardVisible: true,
    clipboardDetailVisible: false,
    clipboardDetailId: 'json-rec',
    rightExtent: 0,
  });
  await waitFor(() => {
    expect(detail.querySelector('.clipboard-detail-content')).toBeNull();
    expect(detail.querySelector('.clipboard-detail-metadata')).toBeNull();
  });
});

it('keeps translate view content, active tab, and enabled actions frozen during collapse animation and signals frame-0 ready', async () => {
  const template = first();
  records = [
    template,
    { ...template, id: 'tr-rec', kind: 'text', text: 'Hello world' },
  ];
  let tookOnce = false;
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_detail_ready') return null;
    if (name === 'clipboard_translation_take') {
      if (tookOnce) return null;
      tookOnce = true;
      return { recordId: 'tr-rec', text: 'Hello world' };
    }
    if (name === 'translation_run') {
      const req = args as { text: string; source: string; targets: string[] };
      return {
        id: 'tr-test',
        text: req.text,
        sourceLanguage: req.source,
        translation: {
          requestedSource: req.source,
          engine: bridge.snapshot.translationEngine,
          strategyVersion: 1,
          detections: [{ language: 'en', confidence: 0.99 }],
        },
        targetLanguages: req.targets,
        translations: req.targets.map((target) => (target === 'ja' ? 'こんにちは' : '你好世界')),
      };
    }
    return baseInvoke(name, args);
  });
  bridge.snapshot.translationPreferences = {
    ...bridge.snapshot.translationPreferences,
    sourceLanguage: 'auto',
    primaryLanguage: 'zh-CN',
    secondaryLanguage: 'ja',
  };
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = false;
  bridge.snapshot.window.clipboardDetailTranslate = false;
  bridge.snapshot.window.clipboardDetailId = 'tr-rec';
  bridge.snapshot.window.rightExtent = 0;

  await mount('clipboard-detail');
  await emit('window_state', {
    ...bridge.snapshot.window,
    clipboardVisible: true,
    clipboardDetailVisible: true,
    clipboardDetailTranslate: true,
    clipboardDetailId: 'tr-rec',
    rightExtent: 0,
    detailRevealRevision: 11,
  });

  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(detail.getAttribute('data-translate-view')).toBe('true'));
  await flushFrames();
  await flushFrames();
  await waitFor(() => {
    expect(calls('clipboard_detail_ready').map((call) => call[1])).toEqual([{ revision: 11 }]);
  });

  await waitFor(() => expect(within(detail).getByText('你好世界')).toBeTruthy());
  const secondaryTab = within(detail).getByRole('tab', { name: /Japanese|Secondary/i });
  fireEvent.click(secondaryTab);
  await waitFor(() => expect(within(detail).getByText('こんにちは')).toBeTruthy());
  expect(secondaryTab.getAttribute('aria-selected')).toBe('true');
  const copyBtnBefore = detail.querySelector<HTMLButtonElement>('[data-action="copy"] button');
  expect(copyBtnBefore?.disabled).toBe(false);

  // Rust resets clipboardDetailTranslate = false (and may clear clipboardDetailId) on collapse frame 0 while rightExtent > 0.
  await emit('window_state', {
    ...bridge.snapshot.window,
    clipboardVisible: true,
    clipboardDetailVisible: false,
    clipboardDetailTranslate: false,
    clipboardDetailId: null,
    rightExtent: 280,
    detailRevealRevision: 11,
  });
  expect(detail.getAttribute('data-translate-view')).toBe('true');
  expect(within(detail).getByText('こんにちは')).toBeTruthy();
  expect(detail.querySelector('[role="tab"][data-tab="secondary"]')?.getAttribute('aria-selected')).toBe('true');
  expect(detail.querySelector('[data-meta="characters"]')?.textContent).toContain('5');
  expect(detail.querySelector<HTMLButtonElement>('[data-action="copy"] button')?.disabled).toBe(false);

  // Once settled at rightExtent = 0, translate view clears cleanly.
  await emit('window_state', {
    ...bridge.snapshot.window,
    clipboardVisible: true,
    clipboardDetailVisible: false,
    clipboardDetailTranslate: false,
    clipboardDetailId: null,
    rightExtent: 0,
    detailRevealRevision: 11,
  });
  await waitFor(() => expect(detail.getAttribute('data-translate-view')).toBeNull());
});

it('signals clipboard_detail_ready via dual-rAF only after frame-0 content commits, deduplicates per revision, and invalidates warm L1 cache while closed', async () => {
  const template = first();
  records = [
    template,
    { ...template, id: 'gated-rec', kind: 'text', text: 'Ready-gated detail body' },
  ];
  let releaseDetail: ((value: unknown) => void) | null = null;
  let detailFetchCount = 0;
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_detail_ready') return null;
    if (name === 'clipboard_record_detail' && (args as { recordId?: string })?.recordId === 'gated-rec') {
      detailFetchCount += 1;
      if (detailFetchCount === 1) {
        return new Promise((resolve) => { releaseDetail = resolve; });
      }
    }
    return baseInvoke(name, args);
  });

  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = false;
  bridge.snapshot.window.clipboardDetailId = 'gated-rec';
  bridge.snapshot.window.rightExtent = 0;
  bridge.snapshot.window.detailRevealRevision = 0;

  await mount('clipboard-detail');
  // Transition into true deferred reveal (rightExtent === 0) without mount() overwriting rightExtent.
  await emit('window_state', {
    ...bridge.snapshot.window,
    clipboardVisible: true,
    clipboardDetailVisible: true,
    clipboardDetailId: 'gated-rec',
    rightExtent: 0,
    detailRevealRevision: 7,
  });
  await waitFor(() => expect(releaseDetail).not.toBeNull());
  await flushFrames();
  await flushFrames();
  // Must NOT signal ready while clipboard_record_detail is still in flight.
  expect(calls('clipboard_detail_ready')).toHaveLength(0);

  await act(async () => {
    releaseDetail!({
      ...records[1],
      sourceApp: null,
      files: [],
      filesTotalCount: 0,
      hasExistingFile: false,
    });
  });

  // Primary dual-rAF path signals ready after two frames (without relying on the 24ms timer).
  await flushFrames();
  await flushFrames();
  await waitFor(() => {
    expect(calls('clipboard_detail_ready').map((call) => call[1])).toEqual([{ revision: 7 }]);
  });

  // Same revision updates (e.g. animation frames) must not emit duplicate ready calls.
  await emit('window_state', {
    ...bridge.snapshot.window,
    clipboardVisible: true,
    clipboardDetailVisible: true,
    clipboardDetailId: 'gated-rec',
    rightExtent: 240,
    detailRevealRevision: 7,
  });
  await flushFrames();
  await flushFrames();
  expect(calls('clipboard_detail_ready')).toHaveLength(1);

  // Close completely (warm visible clipboard session) and mutate record via clipboard_changed.
  await emit('window_state', {
    ...bridge.snapshot.window,
    clipboardVisible: true,
    clipboardDetailVisible: false,
    clipboardDetailId: 'gated-rec',
    rightExtent: 0,
    detailRevealRevision: 7,
  });
  const fetchesBeforeChanged = detailFetchCount;
  records[1] = { ...records[1], text: 'Updated after closed invalidation' };
  await emit('clipboard_changed', { changedIds: ['gated-rec'] });
  // Must NOT spuriously re-fetch while detail pane is closed.
  expect(detailFetchCount).toBe(fetchesBeforeChanged);

  // Re-opening with revision 8 fetches fresh content (evicted by clipboard_changed) and signals revision 8.
  await emit('window_state', {
    ...bridge.snapshot.window,
    clipboardVisible: true,
    clipboardDetailVisible: true,
    clipboardDetailId: 'gated-rec',
    rightExtent: 0,
    detailRevealRevision: 8,
  });
  await waitFor(() => expect(screen.getByText('Updated after closed invalidation')).toBeTruthy());
  await flushFrames();
  await flushFrames();
  await waitFor(() => {
    expect(calls('clipboard_detail_ready').map((call) => call[1])).toEqual([
      { revision: 7 },
      { revision: 8 },
    ]);
  });
});

it('does not flash previous record when collapsing during a cold switch and recovers in-flight image OCR on mid-collapse reversal', async () => {
  const template = first();
  records = [
    template,
    { ...template, id: 'cold-a', kind: 'text', text: 'Record A body' },
    { ...template, id: 'cold-b', kind: 'text', text: 'Record B body' },
    {
      ...template,
      id: 'ocr-img',
      kind: 'image',
      text: '',
      ocrText: '',
      imageIndexStatus: 'pending',
      width: 320,
      height: 240,
      size: 4096,
      characterCount: null,
    },
  ];
  let holdColdB = true;
  let ocrAttempts = 0;
  let releaseSecondOcr: ((text: string) => void) | null = null;
  const baseInvoke = bridge.invoke.getMockImplementation()!;
  bridge.invoke.mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'clipboard_detail_ready') return null;
    if (name === 'clipboard_record_detail' && (args as { recordId?: string })?.recordId === 'cold-b' && holdColdB) {
      return new Promise(() => {});
    }
    if (name === 'clipboard_image') return 'data:image/png;base64,iVBORw0KGgo=';
    if (name === 'clipboard_image_text_extract') {
      ocrAttempts += 1;
      if (ocrAttempts === 1) {
        return new Promise(() => {});
      }
      return new Promise<string>((resolve) => { releaseSecondOcr = resolve; });
    }
    return baseInvoke(name, args);
  });

  bridge.snapshot.capabilities.imageOcr = true;
  bridge.snapshot.window.clipboardVisible = true;
  bridge.snapshot.window.clipboardDetailVisible = true;
  bridge.snapshot.window.clipboardDetailId = 'cold-a';
  bridge.snapshot.window.rightExtent = bridge.snapshot.window.clipboardDetailWidth;

  await mount('clipboard-detail');
  const detail = await screen.findByRole('region', { name: 'Clipboard preview' });
  await waitFor(() => expect(within(detail).getByText('Record A body')).toBeTruthy());

  // Cold-switch to uncached cold-b (held forever), then collapse mid-load: cold-a must NOT flash back.
  await emit('window_state', {
    ...bridge.snapshot.window,
    clipboardVisible: true,
    clipboardDetailVisible: true,
    clipboardDetailId: 'cold-b',
    rightExtent: bridge.snapshot.window.clipboardDetailWidth,
  });
  expect(within(detail).queryByText('Record A body')).toBeNull();

  await emit('window_state', {
    ...bridge.snapshot.window,
    clipboardVisible: true,
    clipboardDetailVisible: false,
    clipboardDetailId: 'cold-b',
    rightExtent: 240,
  });
  expect(within(detail).queryByText('Record A body')).toBeNull();
  holdColdB = false;

  // Settle closed, then open image record and start OCR extraction.
  await emit('window_state', {
    ...bridge.snapshot.window,
    clipboardVisible: true,
    clipboardDetailVisible: false,
    clipboardDetailId: 'ocr-img',
    rightExtent: 0,
  });
  await emit('window_state', {
    ...bridge.snapshot.window,
    clipboardVisible: true,
    clipboardDetailVisible: true,
    clipboardDetailId: 'ocr-img',
    rightExtent: bridge.snapshot.window.clipboardDetailWidth,
  });
  const textTab = await within(detail).findByRole('tab', { name: 'Text' });
  fireEvent.click(textTab);
  await waitFor(() => expect(ocrAttempts).toBe(1));

  // Collapse mid-OCR (cancels attempt 1), then reverse mid-collapse back to the same record.
  await emit('window_state', {
    ...bridge.snapshot.window,
    clipboardVisible: true,
    clipboardDetailVisible: false,
    clipboardDetailId: 'ocr-img',
    rightExtent: 240,
  });
  await emit('window_state', {
    ...bridge.snapshot.window,
    clipboardVisible: true,
    clipboardDetailVisible: true,
    clipboardDetailId: 'ocr-img',
    rightExtent: 240,
  });
  await waitFor(() => expect(ocrAttempts).toBe(2));
  await act(async () => { releaseSecondOcr?.('Recovered OCR text'); });
  await waitFor(() => expect(within(detail).getByText('Recovered OCR text')).toBeTruthy());
});

it('keeps Windows offscreen detail mounted yet non-interactive during deferred reveal, gates viewport/divider until rightExtent opens, and aligns CSS transition to 250ms ease-in-out', async () => {
  const stylesCss = readFileSync('src/styles.css', 'utf8');
  const clipboardCss = readFileSync('src/clipboard/clipboard.css', 'utf8');
  const style = document.createElement('style');
  style.textContent = `${stylesCss}\n${clipboardCss}`;
  document.head.appendChild(style);
  const prevPlatform = document.documentElement.dataset.platform;
  const prevNativeHistory = document.documentElement.dataset.nativeHistory;
  try {
    bridge.snapshot.capabilities.platform = 'windows';
    bridge.snapshot.capabilities.nativeHistory = false;
    bridge.snapshot.window.clipboardVisible = true;
    bridge.snapshot.window.clipboardDetailVisible = false;
    bridge.snapshot.window.clipboardDetailId = 'first';
    bridge.snapshot.window.rightExtent = 0;

    await mount('clipboard');
    await waitFor(() => expect(row('first')).toBeTruthy());

    // Enter deferred reveal: detail is visible & mounted offscreen, rightExtent is still 0.
    await emit('window_state', {
      ...bridge.snapshot.window,
      clipboardVisible: true,
      clipboardDetailVisible: true,
      clipboardDetailId: 'first',
      rightExtent: 0,
      detailRevealRevision: 1,
    });
    const shell = document.querySelector<HTMLElement>('.translation-shell');
    const detailClip = document.querySelector<HTMLElement>('.translation-clip');
    const historyClip = document.querySelector<HTMLElement>('.history-clip');
    expect(detailClip).not.toBeNull();
    expect(detailClip?.hidden).toBe(false);
    expect(detailClip?.getAttribute('aria-hidden')).toBe('true');
    expect(detailClip?.hasAttribute('inert')).toBe(true);
    expect(shell?.dataset.viewportWidth).toBe(String(bridge.snapshot.window.clipboardWidth));
    expect(document.querySelector('.history-divider')).toBeNull();

    // Windows full-canvas stage disables CSS width transition on .history-clip.
    expect(window.getComputedStyle(historyClip!).transition).toBe('none');

    // Non-native preview (non-windows) aligns .history-clip width transition to 0.25s cubic-bezier(0.42, 0, 0.58, 1).
    document.documentElement.dataset.platform = 'macos';
    document.documentElement.dataset.nativeHistory = 'false';
    const previewStyle = window.getComputedStyle(historyClip!);
    expect(previewStyle.transitionDuration).toBe('0.25s');
    expect(previewStyle.transitionTimingFunction).toBe('cubic-bezier(0.42, 0, 0.58, 1)');

    // Once rightExtent > 0 starts opening, the Windows divider appears and detail becomes interactive.
    await emit('window_state', {
      ...bridge.snapshot.window,
      clipboardVisible: true,
      clipboardDetailVisible: true,
      clipboardDetailId: 'first',
      rightExtent: 120,
      detailRevealRevision: 1,
    });
    await waitFor(() => expect(document.querySelector('.history-divider')).not.toBeNull());
    expect(detailClip?.getAttribute('aria-hidden')).toBe('false');
    expect(detailClip?.hasAttribute('inert')).toBe(false);
    expect(shell?.dataset.viewportWidth).toBe(
      String(bridge.snapshot.window.clipboardWidth + bridge.snapshot.window.clipboardDetailWidth),
    );

    // During collapse (clipboardDetailVisible = false, rightExtent > 0), divider stays visible while detail turns inert.
    await emit('window_state', {
      ...bridge.snapshot.window,
      clipboardVisible: true,
      clipboardDetailVisible: false,
      clipboardDetailId: 'first',
      rightExtent: 120,
      detailRevealRevision: 1,
    });
    expect(document.querySelector('.history-divider')).not.toBeNull();
    expect(detailClip?.hidden).toBe(false);
    expect(detailClip?.getAttribute('aria-hidden')).toBe('true');
    expect(detailClip?.hasAttribute('inert')).toBe(true);
  } finally {
    style.remove();
    if (prevPlatform === undefined) delete document.documentElement.dataset.platform;
    else document.documentElement.dataset.platform = prevPlatform;
    if (prevNativeHistory === undefined) delete document.documentElement.dataset.nativeHistory;
    else document.documentElement.dataset.nativeHistory = prevNativeHistory;
  }
});
