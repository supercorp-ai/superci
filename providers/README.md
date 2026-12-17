# Providers

One file per provider SuperCI can route jobs to: its machines, and its prices, billing rules and free amounts over
time, with where each was read. They are SuperCI's one source for them: Core's build script checks each file and
builds it into the program as tables (nothing is read at run time), and superci.dev and the benchmarks read the same
files. [`schema.json`](schema.json) says what each may hold; editors check against it.

- `kind`: `runner-service` (reached by a GitHub label: Blacksmith, Namespace…), `cloud` (SuperCI starts machines
  there: AWS, Cloudflare, Modal) or `code-host` (the CI's own runners, for comparison: GitHub, GitLab).
- Money is a decimal string in US dollars, as the provider writes it; it is kept exactly (to 9 decimal places).
- `machines`: each label a runner service takes, its size, and how much of the free amount a minute of it uses
  (`free_units_per_minute`). A machine no longer offered gets an `until` day; it is never taken out.
- `terms` is a history. Each entry says what changed from a day on (`effective_from`, else `read_on`) and the rest
  carries over from earlier ones; the first says `billing` and `free` and prices every machine. A job is counted at
  the terms of its day.
- `billing`: how a job's time is rounded before it is billed: up to whole `increment_ms`, at least `minimum_ms`, the
  first `grace_ms` past an increment not counted. `stated: false`: the provider's pages do not say, so whole minutes
  are assumed.
- `sources`: where it was read, and on what day.

## Changing a provider

Add a terms entry: never edit or remove one. A pull request that changes an entry or a machine, or removes a
file, fails its build (the check compares with main's files). A mistake in an entry is put right by a new entry
whose `notes` say so. Then run

```sh
cargo test -p superci-core --lib catalog
```

A new provider is a new file; providers that run GitHub's runner image and take a label are welcome.
