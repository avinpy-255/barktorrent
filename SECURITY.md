# Security Policy

## Supported Versions

During pre-1.0 development, security fixes land on `main`. Once `1.0.0` is released, the latest minor release series is supported with security updates.

## Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub issues.**

Report vulnerabilities privately via **GitHub Security Advisories** (the "Report a vulnerability" button on the repository's Security tab).

We aim to acknowledge reports within 72 hours and follow a **90-day coordinated disclosure window**.

## Security Scope

Key areas of concern for Bark Torrent include:

- Path traversal and filename sanitization in `.torrent` metadata (`SEC-01`)
- Malformed bencode, oversized metadata, and RSS/XML entity expansion (`SEC-02`, `SEC-03`)
- Local IPC socket/pipe permissions (`SEC-04`)
- Web UI authentication, CSRF, TLS, and DNS rebinding protections (`SEC-06`)
- External hook command execution without shell interpolation (`SEC-07`)
