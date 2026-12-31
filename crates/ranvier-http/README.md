# ranvier-http

A thin HTTP server for Rust. A handler is an async function: its arguments are taken out of the request, what it
returns is the response, and both together are the contract that
[`ranvier-openapi`](https://crates.io/crates/ranvier-openapi) makes a document of. It does not need `ranvier`.

- [Building an HTTP API](https://ranvier.studio/guides/http/)
- [Authentication and authorization](https://ranvier.studio/guides/signing-in/)
- [Running and shutting down a server](https://ranvier.studio/guides/running/)
- [Handling duplicate requests](https://ranvier.studio/guides/twice/)

Part of [Ranvier](https://github.com/ranvier-rs/ranvier): business workflows of several steps that know how far they got.
