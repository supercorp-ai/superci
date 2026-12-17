# Provider catalog

`catalog.json` holds every price, free amount and billing rule SuperCI counts with, and where each was read. The
benchmarks and superci.dev read it from here, at a commit they name. It is written from
[`crates/core/src/catalog.rs`](../crates/core/src/catalog.rs) and the runner services in
[`crates/core/src/vendors.rs`](../crates/core/src/vendors.rs): change those, then run

```sh
cargo test -p superci-core --lib catalog
```

which rewrites this file (the first run fails to say it did). Commit the two together.

- Money is decimal strings in US dollars, as each provider writes it.
- `billing`: how a job's time is rounded before it is billed: up to whole `increment_ms`, at least `minimum_ms`,
  the first `grace_ms` past an increment not counted. `stated: false`: the provider's pages do not say, so whole
  minutes are assumed.
- A runner service's `allowance` is its account's, not each machine's; `allowance_units_per_minute` is how much of
  it a minute of that machine uses.
- GitHub's Linux labels appear twice: `private` at its price, and `public`, a bigger machine that is free.
- `sources`: where each part was read (`read_on`), and when the provider says it took effect (`effective_from`).
