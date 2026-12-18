# Providers

Every provider SuperCI can send jobs to has a folder here: `providers/<id>/provider.json`, and its logo
(`logo.svg` or `logo.png`, a square tile) beside it; the dashboard shows it. An SVG logo's `path` with
`class="mark"` is also shown alone, in buttons. These files are SuperCI's one source for what each provider offers, its
prices, billing rules, free amounts and limits, and where each was read. Core's build script checks them and builds
them into the program as tables, so nothing is parsed while it runs. [`schema.json`](schema.json) says what a file
may hold; editors check against it.

## The shape

- `type`: `runner-service` (jobs reach it by its label: Blacksmith, Namespace…), `cloud` (SuperCI starts machines
  there: AWS, Cloudflare, Modal) or `code-host` (the CI's own runners: GitHub, GitLab).
- `sources`: where things were read, each with an id, its address and the day. Every row names one.
- `offerings`: the machines it offers. One size has a label and `ram_gb`. Sizes to choose from have `cpu` as
  choices or a range, `ram_gb_per_cpu`, and a label with `{cpu}` and `{ram_gb}` in it (or none, where their owners
  name them, as GitHub's larger runners). `units_per_minute` says how much of the provider's own unit (free minutes,
  GitLab's compute minutes) a minute uses. `capabilities` are facts the provider states: nested virtualization,
  Docker, sudo, IPv6, a fixed outbound address, macOS and Xcode versions.
- `prices`, `billing`, `free`, `limits`: dated rows. Each holds from its `from` day until its `until`, or until a
  later row takes over. A row's `where` says what it is for: an offering, an OS, arch or size, a region, a plan,
  public or private repositories, a GPU, a product, spot or on-demand capacity, accounts made before or after a day. The row naming the most of
  what is asked wins; a row naming an offering wins over one naming its size.
- A price is for a `meter` (`machine`, `unit`, `cpu`, `core`, `memory_gb`, `memory_gib`, `disk_gb`, `gpu`,
  `ipv4`, `data_sent_gb`) and a `per` (`each`, `second`, `minute`, `hour`, `month`). It is an exact decimal in US
  dollars, or in another `currency` with its rates in [`currencies.json`](currencies.json), or `live`: read from
  the provider when needed (with an amount beside it to start from when it cannot be).
- `billing`: how time is rounded: up to whole `increment_seconds`, at least `minimum_seconds`, the first
  `grace_seconds` past an increment not counted; whether the provider says so (`stated`), it is `assumed` (whole
  minutes, the most any bills) or a bill showed it (`measured`).
- `free`: none, minutes, minutes by plan, credit, a trial, or usage `included` each month; how it resets, whose it
  is, and the offerings it is for.

Each value is written once. A price change is a new row with its day; a mistake is put right in place, and git keeps
what was there. Each SuperCI release carries the files as they were when it was built.

## Coming providers

A provider SuperCI cannot use yet has a folder too, with `"status": "coming"` and `coming`: a short line for what
SuperCI will do there (`runners`, `control_plane` or `code_host`). It needs only its name, type, website and logo; prices,
offerings and limits may be kept as for any other, with their sources, and are checked the same way. SuperCI never sends
it a job or prices one: it is not built into the program's tables, only listed (the dashboard's "Soon" rows, the site's
upcoming providers). When SuperCI supports it, the status goes and the rest of its file is filled in.

## Changing a provider, or adding one

Change or add the folder, then run

```sh
cargo test -p superci-core --lib catalog providers_file
```

A provider that runs GitHub's runner image and takes jobs by a label is welcome: a folder with its offerings,
prices, billing rule, free amount, longest job, GitHub App and logo, each with its source.

## Benchmarks

`benchmarks.json` is [superci-benchmarks](https://github.com/superci-benchmarks/providers)' `data/routing.json` at one
of its commits, copied by `./scripts/benchmarks-sync.sh <its checkout>` before a release. For each benchmarked machine
it gives:
- its speed on the standard workloads against GitHub's 4-vCPU runner (1);
- how much its times spread;
- its median wait for a machine;
- its recent failures.

SuperCI builds it in, as it builds in the providers. A job's estimate on a row uses it only where this CI's own jobs
have not shown how that row compares with the rows the job ran on (see `crates/core/src/estimate.rs`). Nothing about a
CI's jobs goes back to the benchmarks.

SuperCI's own rows (AWS spot, Cloudflare and Modal at 4 CPUs) are measured too, with SuperCI's labels, from a public
copy of the benchmarks repository whose jobs a SuperCI control plane runs (its `own-rows.yml`). Their rounds are
archived in superci-benchmarks like the providers', unpriced there (SuperCI prices its own rows itself).

## One source, read everywhere

Each fact has one home, and everything else reads a published copy of it:
- **Providers' offerings, prices, billing, free amounts and limits:** these folders. Change them here alone.
- **Measurements:** superci-benchmarks. `benchmarks.json` is its snapshot at a named commit, changed only by
  `./scripts/benchmarks-sync.sh`.

Each release attaches `providers.json` to its GitHub release (`./scripts/providers-bundle.sh`): every provider with its
logo in it, the currencies and the benchmarks' snapshot, with the release's version and commit. The site's build reads it
from the latest release, so its prices are always the released program's and never ahead of it. The benchmarks read
these folders at a pinned SuperCI commit. Nothing copies them by hand.
