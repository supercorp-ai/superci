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
- `github_app`: a runner service's GitHub App, linked and checked to be installed. `other_github_apps`: its other Apps
  that take jobs too, such as an older one; any of them installed is enough.
- `sources`: where things were read, each with an id, its address and the day. Every row names one. A `quote` is the
  page's own words (pieces of them joined by " … "): each day `scripts/providers-freshness.py` checks that they are
  still on the page, that the page answers, and that it was read in the last 120 days.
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

- `plans`: the plans it sells, each with an id that rows name (`where.plan`, `minutes_by_plan`, `credit_usd_by_plan`);
  one may be the `default`, the plan an account has unless it says. A plan a row names must be one of them.
- `fees`: what is charged whatever the use, a row each: a `plan`'s fee, a `seat`, a `licence`, an `addon` (SSO, audit
  logs), a `slot` (a job at once or an agent bought), a `resource` kept (a static IP) or a `minimum` (paid when use
  comes to less; use counts toward it). Each is an amount `per` month or year, `billed` monthly or yearly (a monthly
  price billed yearly is `per: month, billed: yearly`; a yearly price with "two months free" is its own row). Seats and
  slots say what they are `counted` by (members, active users, committers, the month's peak of jobs at once…), how many
  the plan `included`, and the `min` and `max`. A licence priced by how much is used has `tiers`, by what
  `tiered_by` counts (RunsOn's launches a month). Usage a fee includes (a credit as big as the fee, or bigger) is a
  `free` row for the plan, not part of the fee.
- Prices may also be for a `quantity` (1,000,000 requests), in `tiers` by how much is used in a month (`graduated`, or
  `volume`: all of it at the whole's tier), capped a month (`cap_per_month` in money, `cap_hours_per_month`), say their
  `basis` (CPU used, memory set aside, idle time) and whether `tax` is included. A row's `where` may also say `usage`
  (within the plan's included amount, or beyond it), `runner` (hosted, or self-hosted: a platform fee), `storage`
  (artifacts, caches, packages, objects, databases…), `state` (a stopped machine's disk), `program` (open source,
  startups…), an `operation` (class A or B, a read or a write), a `class` of the same machines (premium, flex: jobs that
  may wait, non-preemptible), a `size` by its name (nano: half a CPU), a `trial`, an `account` (personal or an
  organization's), an `addon` bought, how much was `topped_up_usd`, and how many `referrals`. Meters beyond machines:
  `request`, `start`, `job`, `build`, `test`, `operation`, an `item` or `object` by its `name` (a code review, a
  snapshot), `storage_gb`, and the same in GiB (`storage_gib`, `data_sent_gib`, `data_received_gib`; the tables take data sent in GiB as
  GB, to the nearest billionth of a dollar), each `per` a
  `day` or `week` too. A price may be billed in whole `block`s (100 GB), for at least `minimum_days`, be a
  `surcharge` on top of another (a Windows licence), have `tiers_of` the plan's included amount (Boat's starts past
  1.5 or 2 times it), cap a month per `seat` or account (`cap_per`), and be in the provider's own `credit`s (a
  currency; packs say what they cost).
- `billing` may also round `down` or to the `nearest` increment, add time up over the `month` before rounding, have a
  `minimum_charge` in money, bill setting a machine up only to `boot_billed_up_to_seconds`, bill `stopped` machines,
  bill or not jobs failing by the provider's fault, and bill at least `minimum_cpus` and `minimum_memory_gib`.
- `free` may also reset each `day`, `week` or `year`, be each `repository`'s, `project`'s, `workspace`'s, `user`'s or
  `machine`'s, last `valid_days`, `require` a card, an application, a credit balance or a promotion code, grow `per_seat`, be `pooled`
  with the provider's other services, be a `credit` in another `currency` or one whose card is charged for more before
  it is gone (`reload_under_usd`), have an included amount for a `quantity` (25,000 of a million), and say what happens past it (`on_exceed`:
  jobs queue, are refused, billed, or the account pauses). A credit may also say what it comes to in `minutes`, where its
  page does. What a row does not `require` is not asked for: where a page does not say whether a card is, the row's
  `notes` do ("Whether a card is needed is not said."). A trial or a welcome credit beside the monthly amount is a row
  with `where: { "trial": true }`.
- `limits` may also say the largest machine (`largest_cpus`, `largest_memory_gb` or `_gib`, `largest_disk_gb`), memory,
  disk and GPUs at once, `repositories`, `seats`, machines started a minute, hour or day, a spend limit and alert
  (`spend_limit_usd`, `spend_alert_usd` a day, week or month, hard or not, how often checked; for one `meter` where it
  says), limits with no field of their own (`named`: deployments a day, replicas), growth `per_seat` (or a `per_seat_percent` of the plan's, never past `per_seat_up_to_plan`'s), and `on_exceed`.
- `multipliers`: a `factor` on a `price` or on the `units` a minute uses, where it says (Modal's regions, 1.15 `up_to`
  1.75; non-preemptible 3; GitLab's open-source projects 0.5).
- `packs`: minutes, credits or storage bought ahead (`size` for an `amount`, how long they last, whether they roll over
  or can be refunded), or a top-up of dollars from `min_amount` to `max_amount`.
- `discounts`: commitments (`term_months`), sustained use, volume, yearly payment, programmes (startups, open source,
  nonprofits, education), referrals, introductory prices and promotions: the most `percent` off and who may have it.
  Where a provider gives exact prices for a discount, they are prices with a `where` instead.

SuperCI prices jobs by machines' time. Its tables take the rows that do that and nothing it does not know: a price in a
meter it prices by, billing rounded up a job or machine at a time, free amounts and limits whose `where` names only what
it knows. A tiered price is taken at its first tier, a price for many as one's. The rest (fees, plans, packs,
discounts, multipliers, requests, storage, surcharges, spend limits, a free amount that needs a promotion code, and rows for a plan's use beyond its amount, for
self-hosted runners or for any `where` key above it does not know) is kept for what it says: the site's compare pages and calculator, and a whole bill.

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
