/** Guard resident startup configuration; explicit menu/shortcut actions stay available. */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

describe('startup configuration', () => {
  it('resident startup does not open translation', () => {
    const config = JSON.parse(fs.readFileSync(path.join(ROOT, 'src-tauri/tauri.conf.json'), 'utf8')) as {
      app: { windows: unknown[] };
    };
    expect(config.app.windows).toEqual([]);
    const source = fs.readFileSync(path.join(ROOT, 'src-tauri/src/main.rs'), 'utf8');
    const setupTail = source.split('clipboard_runtime::start(app.handle());')[1].split('.build(tauri::generate_context!())')[0];
    expect(setupTail).not.toContain('windows::show');
    const reopenArm = source.split('tauri::RunEvent::Reopen')[1].split('tauri::RunEvent::ExitRequested')[0];
    expect(reopenArm).toContain('records_runtime::open_settings_window(app)');
    expect(reopenArm).not.toContain('windows::show');
    expect(reopenArm).not.toContain('translation');
    expect(source).toContain('tray.build(app)?;');
    expect(source).toContain('app.global_shortcut().register(*shortcut)');
  });

  it('clipboard image policy allows only local preview sources', () => {
    const config = JSON.parse(fs.readFileSync(path.join(ROOT, 'src-tauri/tauri.conf.json'), 'utf8')) as {
      app: { security: { csp: string } };
    };
    const policy = new Map<string, Set<string>>();
    for (const directive of config.app.security.csp.split(';')) {
      const parts = directive.trim().split(/\s+/).filter(Boolean);
      if (parts.length > 0) {
        policy.set(parts[0], new Set(parts.slice(1)));
      }
    }
    const media = ['blob:', 'nami-media:', 'http://nami-media.localhost'];
    expect([...policy.get('img-src')!].sort()).toEqual(["'self'", 'data:', ...media].sort());
    for (const directive of ['default-src', 'script-src', 'connect-src']) {
      for (const source of media) {
        expect(policy.get(directive)!.has(source)).toBe(false);
      }
    }
  });
});
