// Made of examples/ by `cargo xtask templates --write`.
&[
    Template {
        name: "order",
        about: "An order in several steps, with an API over HTTP. It needs no database",
        files: &[
            ("Cargo.toml", include_str!("order/manifest.toml")),
            ("src/main.rs", include_str!("order/src/main.rs")),
            ("src/shop.rs", include_str!("order/src/shop.rs")),
            ("src/tests.rs", include_str!("order/src/tests.rs")),
        ],
    },
    Template {
        name: "hello",
        about: "An API over HTTP without a workflow",
        files: &[
            ("Cargo.toml", include_str!("hello/manifest.toml")),
            ("openapi.json", include_str!("hello/openapi.json")),
            ("src/main.rs", include_str!("hello/src/main.rs")),
            ("src/tests.rs", include_str!("hello/src/tests.rs")),
        ],
    },
]
