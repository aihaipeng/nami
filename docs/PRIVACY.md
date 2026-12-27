# Privacy Policy

**Effective Date:** 2026-12-28  
**Project:** Nami (`com.namipaste.nami`)  
**Website:** https://namipaste.com  
**Contact:** support@namipaste.com

Nami is built with a **local-first** architecture. No account is required, and Nami does **not** collect analytics, crash telemetry, usage tracking, or personal identifiers.

## 1. What Stays Strictly on Your Device

- **Clipboard history** (text, rich text, images, file paths, notes, bookmarks, and extracted OCR text) is stored locally in SQLite (`nami.sqlite3`) inside your OS user application data directory.
- **OCR processing** runs completely offline using Apple Vision on macOS and bundled PP-OCRv5 / WinRT OCR on Windows.
- **Apple Translate** (macOS 15+) runs on-device without sending text to remote servers.
- **Translation results** are held in memory for the current session only and are never written to the database.
- **Sensitive copy protection**: Nami respects standard OS concealed/transient clipboard flags (such as `org.nspasteboard.ConcealedType`, `ExcludeClipboardContentFromMonitorProcessing`, password-input focus detection, and configurable app/type/regex ignore rules).

## 2. Optional On-Demand Network Requests

Nami makes outbound network requests **only** in the following user-controlled cases:

1. **Online Link Previews** (enabled by default; can be turned off anytime in **Settings → Appearance → Smart Views → Link Previews**):
   - When you view a clipboard entry containing a public HTTP/HTTPS URL, Nami fetches page metadata (title, favicon, cover image) from the target host (and public oEmbed metadata for supported sites such as YouTube, Vimeo, Spotify, Figma, and Reddit).
   - Private/local hosts, credentials, sensitive query parameters (e.g., tokens, API keys), and tracking parameters are stripped or blocked before any request is sent.
2. **Cloud Translation** (only when you explicitly trigger translation and select a cloud service or enable auto-fallback):
   - Selected or copied text is sent to **Microsoft Edge Translate** or **Google Translate** solely to return the translation.
   - On macOS 15+, you can select **Apple Translate** and disable **Auto-Fallback** to keep translation 100% offline.
3. **Update Checks** (only when you click **Check for Updates** in **Settings → About**):
   - Nami queries GitHub Releases (`api.github.com` / `github.com/aihaipeng/nami/releases`) to check whether a newer version is available.

## 3. Release Verification

Official release binaries are built directly from this public repository via GitHub Actions and published with `SHA256SUMS.txt` checksums and GitHub Artifact Attestations on GitHub Releases.

## 4. Data Control & Deletion

You own all local data. You can delete individual items, clear categories in **Settings → Storage**, or remove the local application data directory at any time:

- **macOS:** `~/Library/Application Support/com.namipaste.nami/`
- **Windows:** `%APPDATA%\com.namipaste.nami\` and `%LOCALAPPDATA%\com.namipaste.nami\`
