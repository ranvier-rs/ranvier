# Security Policy

## Supported Versions

| Version | Supported |
|---------|-----------|
| 0.59.x  | ⚠️ Latest published line. Reports are answered, but **no fixes are released** until 0.60 |
| < 0.59  | ❌ No active maintenance promise |

Ranvier is a **single-maintainer project**. Only the latest 0.x minor line is
supported, and it normally receives security and correctness fixes. **0.59.x is
an exception:** 0.60 is being written anew, and until it is published there is
no 0.59.1. What is wrong with 0.59 and how to protect an application is on the
[Known Issues](KNOWN_ISSUES.md) page. Two entries concern security: JSON
requests sent by a page of another site, and the address the Inspector listens
on. Support and MSRV are never changed silently.

## Reporting a Vulnerability

We take security issues seriously. If you discover a security vulnerability in Ranvier, please report it responsibly.

### How to Report

1. **DO NOT** open a public GitHub issue for security vulnerabilities.
2. Email **contact@cellaxon.com** with:
   - A description of the vulnerability
   - Steps to reproduce
   - Potential impact assessment
   - Any suggested remediation (optional)

### What to Expect

Security response is **best-effort**. The times below are targets that the
maintainer works toward, not guarantees. The times for a fix do not apply to
0.59.x: there the target is to publish a way around the problem on the
[Known Issues](KNOWN_ISSUES.md) page in the same time, and to have the fix in
0.60.

| Stage | Target |
|-------|--------|
| Acknowledgment | **48 hours** |
| Initial assessment | **5 business days** |
| Critical fix | **7 calendar days** |
| High fix | **14 calendar days** |
| Public disclosure | After fix is released, or **90 days** max |

When the maintainer is unavailable, replies and follow-up work can take longer
than the targets above.

A High or Critical dependency finding blocks publication even after it is
triaged.

### Severity Classification

| Severity | Description | Response Target |
|----------|-------------|---------------|
| **Critical** | Remote code execution, data breach, auth bypass | 7 days (best-effort) |
| **High** | Privilege escalation, significant data exposure | 14 days (best-effort) |
| **Medium** | Limited impact, requires specific conditions | 30 days (best-effort) |
| **Low** | Minimal impact, defense-in-depth improvement | Next release cycle |

## CVE Process

1. Vulnerability confirmed → CVE ID requested via MITRE or GitHub Security Advisories
2. Fix developed and reviewed in private branch
3. Security advisory published on GitHub
4. Patched version released to crates.io
5. RustSec advisory submitted (if applicable)

## Security Best Practices for Ranvier Applications

See the [Security Hardening Guide](https://ranvier.studio/docs/security-hardening) for:
- OWASP Top 10 compliance patterns
- Production deployment security checklist
- Input validation and sanitization
- Security header configuration

## Automated Supply-Chain Gates

Maintainers install the exact reviewed scanner versions and run the shared
wrapper. The wrapper preserves RustSec JSON, validates any exception record,
and runs the license/source policy from `deny.toml`:

```bash
cargo install cargo-audit --version 0.23.0 --locked
cargo install cargo-deny --version 0.22.3 --locked
node scripts/supply_chain_gate.mjs --self-test
```

The gate runs on relevant pull requests and `main` pushes, every Monday at
03:17 UTC, and from the release bundle. The tracked
`security/advisory-triage.json` starts empty. Medium/Low/Unknown temporary
exceptions require the maintainer's approval and a separate-session AI review
reference, plus rationale, mitigation, review, and expiry; stale or expired records fail. High/Critical findings cannot be
temporarily allowed for publication.

Release provenance is generated from a clean exact-Rust-1.95 checkout:

```bash
node scripts/release_provenance.mjs --self-test
node scripts/release_provenance.mjs
```

It verifies and hashes every publishable `.crate` file plus a source archive.
Local `provenance.json` is explicitly unsigned. Tag/manual CI bundles the
evidence and applies a GitHub artifact attestation; consumers should verify that
attestation and compare published registry bytes before relying on provenance.

## Acknowledgments

We gratefully acknowledge security researchers who responsibly disclose vulnerabilities. Contributors will be credited in security advisories (unless they prefer anonymity).
