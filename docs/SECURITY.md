# Security Policy

## Supported Versions

Security fixes are provided for the latest stable `1.x` release of Nami (`com.namipaste.nami`) on macOS 13.0+ (Apple Silicon) and Windows 10+ (x64).

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

Instead, report security issues privately via either:

1. **GitHub Security Advisories**: Open a private report under the repository's **Security → Advisories** tab (`https://github.com/atheboron/nami/security/advisories/new`).
2. **Email**: Send details to **support@namipaste.com** with steps to reproduce and affected platform/version.

We aim to acknowledge reports within 72 hours and coordinate a fix before public disclosure.

## Security Architecture Highlights

- **Strict WebView isolation**: Tauri Content Security Policy (CSP) forbids remote scripts and arbitrary navigation; every IPC command is allowlisted per WebView (`clipboard`, `clipboard-detail`, `translation`, `settings`) and re-verified on the Rust side.
- **Link Preview SSRF & Privacy Guards**: Blocks private/loopback/link-local IPv4 and IPv6 ranges, local hostnames, HTTPS→HTTP redirect downgrades, sensitive query parameters, and DNS-rebinding bypasses.
- **Local File & Open-Target Safety**: Blocks UNC/SMB paths for local image/wallpaper reads and falls back to revealing executable/script/disk-image extensions in Finder/Explorer instead of executing them.
- **Zero-Telemetry Logging**: Diagnostic output never logs clipboard contents, URLs, or credentials.
- **Supply-Chain Verification**: Windows offline PP-OCRv5 models are SHA-256 verified during release builds, and official release installers are built on GitHub Actions with `SHA256SUMS.txt` checksums and GitHub Artifact Attestations (`gh attestation verify <installer> --owner atheboron`).
