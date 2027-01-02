//! SuperCI's commands: what the dashboard's pages do, from a terminal or a coding agent. A command that changes
//! something fills in the form its page has and hands it to the dashboard's own code (`Dashboard::act`), so the two
//! cannot differ; one that reads shows what the control plane says. Nothing is asked in the terminal (but a secret's
//! value, typed hidden by a person at one): what a person must do first (a sign-in, in the browser) is said, with the command for it, and the status is 3.
use std::collections::HashMap;

use serde_json::{json, Value};

use crate::dashboard::{day_of, now_ms, job_start_lines, job_words, plane_json, read_keys, run_words, runs_of, with_hosts, sign_in_ended, Background, Dashboard, Task, NOT_SIGNED_IN};
use crate::host::time;
use crate::plane::Plane;
use crate::view::{PlaneView, DASHBOARD_VERSION};
use crate::store;
use crate::used;
use superci_core::sandboxes::Sandboxes;

/// What help is made of: a resource by its name, its commands (a resource, an operation, then what it takes), and
/// what more `superci help <resource>` says. The shape is the Stripe CLI's: `superci <resource> <operation> [id]
/// [--param=value]`, the operations `list`, `retrieve`, `create`, `update` and `delete` wherever they fit. A cloud or a
/// code host is never a command of its own (there will be many of each): it is what an operation takes (`superci
/// runners create aws`, `superci accounts retrieve aws`, `superci connections create github OWNER`).
const HELP: &[(&str, &str, &str)] = &[
    ("dashboard", "  superci dashboard                 Opens your dashboard in the browser (on this machine only, while it runs).",
        "Set up or find SuperCI in your cloud, connect repositories and runner providers, and see your jobs. It opens signed in\nonce you have signed in before. Ctrl-C stops it; your runners keep working without it. With several workspaces it opens on the\none shown last, and the name at the top of its sidebar switches between them.\n\n  --no-browser    Prints its link without opening it.\n\nFor a team there is `superci server`."),
    ("server", "  superci server --url=https://ci.acme.dev [--listen=ADDR:PORT]\n                                    Serves the dashboard to your team, which signs in to it.",
        "Run it on a computer that is always on. People open it at --url, and sign in with GitHub, GitLab, Gitea or Tailscale. Each is\na Viewer, an Operator or an Admin. The first start prints a link to set it up with. Your own `superci dashboard` stays as\nit is.\n\n  --url           Where people open it, with whatever takes https for it in front (Caddy, Tailscale, a load balancer).\n  --listen        Where it listens for that: 127.0.0.1:8977 unless said, 0.0.0.0:8977 for other computers to reach it."),
    ("login", "  superci login [CLOUD]             Signs in with a cloud in the browser (aws, cloudflare, modal), and ends.",
        "A person signs in once; SuperCI keeps that sign-in in its own folder (~/.superci, by workspace) and commands use it\nfrom then on.\nWithout a cloud, the first screen asks which. AWS ends a sign-in after twelve hours at most: looking still works\nafter that, and a change in AWS asks for `superci login aws` again. A sign-in adds an account beside the others:\n`superci login aws --add` signs in to one more AWS account, `superci login modal --add` to one more Modal workspace.\n\n  --no-browser    Prints the link without opening it.\n  --add           One more AWS account, beside those signed in to."),
    ("logout", "  superci logout [CLOUD] [--account=ID]  Removes SuperCI's sign-ins from this machine (the workspace's), or one cloud's.",
        "It also asks Cloudflare to end its sign-in, and the control plane to forget this machine's key. Your control plane\nand runners keep working.\nWith a cloud (aws, cloudflare, modal), only that sign-in goes and the others stay: --account names which AWS\naccount or Modal workspace when several are signed in. Refused while the control plane or runners are still there\n(move or delete them first). Nothing in the cloud is deleted."),
    ("status", "  superci status                    The control plane in use: where, its version, whether jobs can run.",
        "With --json: the control plane, and under \"status\" everything it says of itself (repositories, runner providers,\nlimits, the latest jobs)."),
    ("jobs", "  superci jobs list [--filter='KEY:VALUE …'] [--limit=N] [--after=ID]\n  superci jobs retrieve ID [--bytes=N] [--out=FILE] [--tests]\n  superci jobs retrieve --run=ID [--job=NAME] [--out=FILE] [--tests]",
        "list      Jobs, the newest first: each one's id, how it stands, where it ran, how long, its cost, and why it failed.\n          --filter: only those it holds, as GitHub's search writes it (keys below): `repo:acme/app status:failed\n          created:>=-7d`; a value with spaces in double quotes; `key:a,b` either; `-key:a` not; times, numbers and\n          money compared (`>`, `<=`, `a..b`). --limit: how many (20 unless said, 100 at most). --after=ID: the page\n          after that job (the last line says the command). Any job the control plane keeps (ninety days).\nretrieve  One job the control plane keeps, the latest or an older one: how its start went step by step (what AWS was asked and answered, when its machine booted, when\n          its runner listened), and the end of its log: GitHub's (read with your App's token) or GitLab's, as far back as --bytes\n          says (200000 unless given, four million at most). --out=FILE: its whole log into FILE, whatever its size. GitHub keeps a job's log once the job has ended.\n          --tests: its tests instead, from its whole log: the ones that failed, each with its file and error, and how many\n          passed, failed and were skipped (what Vitest, Jest, Playwright, pytest, cargo and Go say in their output)."),
    ("runs", "  superci runs list [--filter='KEY:VALUE …'] [--limit=N] [--after=ID]\n  superci runs retrieve ID [--tests]\n  superci runs create --workflow=FILE [--job=NAME] [--event=push|pull_request|workflow_dispatch] [--repo=OWNER/NAME] [--runners=api] [--quiet] [--detach]\n  superci runs wait ID [--quiet]\n  superci runs cancel ID",
        "A run is a workflow's jobs together (on GitLab, a pipeline's).\n\nlist      Runs, the newest first: each one's id, how it stands, how many of its jobs ran here, how long it took (from\n          its first job queued to its last one over), what its machines cost together, and the job that was over last:\n          the one the run waited for. --filter, --limit and --after as `superci jobs list` takes them (keys below).\nretrieve  One run kept (ninety days) with its jobs (every attempt of it, when it was run again). --tests: each failed job's tests too,\n          from its whole log: the ones that failed, with their files and errors, and where its artifacts are.\ncreate    Runs a workflow's job from this computer, as GitHub would run it, on a machine as any job here: the working\n          tree as it is (what git tracks, and new files it does not ignore), with nothing pushed. --workflow=FILE runs its\n          jobs (each combination of a matrix a job of its own, each job once those it needs have ended); --job=NAME\n          runs that job and those it needs. --event=push|pull_request|workflow_dispatch (push unless given), with the\n          payload GitHub would send (`github.event`) made from the working tree: --label=NAME, as often as needed,\n          a pull request's labels (added: its action labeled); --input=NAME=VALUE, a manual start's inputs (the rest\n          their defaults); --event-payload=FILE, JSON put over the payload. And what GitHub would give it and cannot\n          here: --secret=NAME=VALUE and --var=NAME=VALUE, as often as needed. --repo=OWNER/NAME: the GitHub repository
          it is of, when the checkout's origin is not GitHub's (else its cache is its own, apart from GitHub's jobs').\n          It waits for the run and prints its jobs' lines, then each step's result and time and what its machines cost;\n          it fails when the run does.\n          --quiet: each step's result, and the last lines of one that failed, not every line (for a coding agent).\n          --detach: says the run's id and ends; `superci runs wait ID` follows it.\n          A job whose first row is a vendor's (Blacksmith, GitHub's own, …) runs there through the repository's carrier\n          (`superci repositories update`); --runners=api keeps every job on SuperCI's own runners.\nwait      Follows a run from a computer to its end, as create does.\ncancel    Stops a run, as GitHub's Cancel does: its jobs not started end (one whose `if` holds after a cancel, as\n          `always()`, runs), and a running one is told to stop (its steps have five minutes), then its machine ends. A GitHub run is cancelled by GitHub, asked with your App's token.\n\nOnly the jobs SuperCI ran are counted: a run's jobs on other runners are not known here."),
    ("planes", "  superci planes list\n  superci planes create aws --region=us-east-1 [--account=ID] | cloudflare [--account=ID] | modal [--account=WORKSPACE]\n  superci planes update [ID] [--confirm]\n  superci planes move ID [--token=TOKEN]\n  superci planes allow [ID]\n  superci planes delete ID --confirm",
        "list      Every control plane found in the clouds signed in to. One is in use at a time.\ncreate    Puts a control plane in a cloud you are signed in to. Nothing else is needed first.\nupdate    Brings the control plane in use (or the one named) to this program's version. (One on your own server is\n          updated there first; then this updates what it has with providers.)\nmove      Moves to another control plane you created: settings, history and runner providers go along, then\n          your code hosts are switched over. No job is lost. From a control plane on your own server, --token is\n          what `superci-control-plane leave` prints there.\nallow     Gives its AWS role what this version asks for (the dashboard's Control plane → Permissions → Allow).\ndelete    Deletes one that is not in use, with what was made for it in its cloud. (Of one on your own server: what it has\n          with providers, and it is forgotten here; what ends it there is said.)"),
    ("runners", "  superci runners list [--queue=NAME]\n  superci runners create aws [--region=us-east-1] [--account=ID --name=WORD] | cloudflare [--account=ID] [--name=WORD] | modal [--account=WORKSPACE] [--name=WORD]\n                         [--queue=NAME]\n  superci runners create daytona [--url=https://…] | e2b | freestyle | blaxel | gaara-sandboxes\n                         [--token-env=NAME]\n  superci runners update CLOUD [--max-jobs=N|none] [--monthly-usd=N|free|none]\n                               [--regions=a,b,c] [--networks=\"REGION subnet-… sg-… [private]\"|none]\n                               [--location=enam|weur|auto|…] [--image=https://…|none]\n  superci runners update computers --without=x64|arm64|size|none\n  superci runners order CLOUD... [--queue=NAME]   (another queue's: CLOUD... or none)\n  superci runners delete CLOUD --confirm [--only-here] [--stop-jobs]",
        "Each takes --queue=NAME where a queue has a say (list, create, order): that queue's, instead of the default queue's.\n\nlist      Runner providers in order, with their limits.\ncreate    Lets a cloud you are signed in to run jobs, in the default queue (--queue=NAME: in that queue instead). --region: where AWS machines start, for a control plane that\n          is not in AWS itself. daytona, e2b, freestyle, blaxel, gaara-sandboxes: with an API key of yours there, read from\n          SUPERCI_DAYTONA_KEY, SUPERCI_E2B_KEY, SUPERCI_FREESTYLE_KEY, SUPERCI_BLAXEL_KEY or SUPERCI_GAARA_KEY\n          (--token-env=NAME for another variable). It is\n          checked, goes to your control plane's secrets and is not kept on this machine; again with another key\n          replaces it. --url: Daytona's API address, when the one it shows with the key is not https://app.daytona.io/api.\n          On a control plane in Modal, everyone in your Modal workspace can read it.\nupdate    A provider's settings: jobs at once, dollars a month (for one with free minutes, past those; `free`:\n          only within its free minutes, credit or included usage, as Blacksmith's and the like are unless set, not AWS's;\n          `none` lifts the limit), and where it starts machines:\n          --regions for aws and aws-on-demand (each its own; aws's spot machines start where a job costs least, the\n          first counted 15% cheaper; aws-on-demand's in order), --location for cloudflare.\n          --networks (AWS's, a\n          network of your own per region; give it once per region) and --image (Cloudflare's) are the account's.\n          --without (your own computers'): jobs that ask for this architecture (x64, arm64) or for more than they give a\n          job (size) may go past them, so nothing says to change it any more (`superci hosts list` says which do); `none`\n          takes it back.\norder     aws (its spot machines), aws-on-demand, cloudflare, modal (its sandboxes), modal-functions (preemptible, a third of a sandbox's price; deployed when put in, taken out until then): the ones named, in that order; any not named is\n          taken out (its settings kept). A job goes to the first that can run it and is within its limits; when one\n          cannot start it, to the next.\ndelete    Takes it out and deletes what SuperCI made for it there. --only-here: forgets it without deleting its\n          part (for when you cannot sign in there). --stop-jobs: also when jobs are running on it."),
    ("workflows", "  superci workflows list\n  superci workflows update [--route-job] [--dry-run]",
        "The workflows of the checkout here (.github/workflows), each job's runs-on read for routing through SuperCI:\nplaced job by job as it is queued, on your clouds or computers, in the order you set. A fork's pull request runs\non GitHub's own runners. The machines of Blacksmith, GitHub and others need a route job in\nthe workflow, which lists its jobs: `uses: supercorp-ai/superci/.github/workflows/route.yml@v0`.\n\nlist      Each job: routed, can be routed, or something else (a list of labels, an expression), with the command\n          that routes it.\nupdate    Rewrites each job that can be routed to\n          `runs-on: ${{ github.event.pull_request.head.repo.fork && 'ubuntu-latest' || 'LABEL' }}` (only that\n          line; GitHub's labels become SuperCI's: `ubuntu-latest` is plain `superci`, GitHub's standard machine for\n          the repository). Where the default queue has Blacksmith, GitHub or another provider that takes jobs only\n          through a route job, it writes that job and points each job's runs-on and needs at it. --route-job: writes it all the same, for\n          providers you plan to add. A job nothing in\n          the order can run is left where it is, with why. Commit and push the files yourself."),
    ("repositories", "  superci repositories update [--repo=OWNER/NAME] [--dry-run]\n  superci repositories list [--gitea=ID]\n  superci repositories update OWNER/NAME --enabled=true|false [--gitea=ID]",
        "On GitHub (which repositories send their jobs here is chosen where the App is installed):\n\nupdate    Adds .github/workflows/superci.yml to this checkout and enables the carrier for the repository: runs\n          from a computer (`superci runs create`) reach GitHub's runners, Blacksmith and others through it.\n          CI jobs reach them through a route job instead (`uses: supercorp-ai/superci/.github/workflows/route.yml@v0`).\n          Commit the file on the default branch and each branch that uses the carrier. Existing files are kept.\n          An unpushed local branch can use its parent on GitHub when Git knows that branch.\n\nOn Gitea (GitLab's are `superci projects`):\n\nlist      The repositories a Gitea connection's token is an administrator of, each with whether its jobs come here.\nupdate    With --enabled=true, the repository's jobs with `runs-on: superci` run here from then on."),
    ("labels", "  superci labels list\n  superci labels create NAME\n  superci labels delete NAME --confirm\n  superci labels ignore NAME",
        "The labels workflows name in `runs-on`: a list, `superci` alone unless you add others. A workflow may name any\nof them (`runs-on: acmeci`, `acmeci/cpu=8`).\n\ncreate    Adds NAME to the list: 2 to 24 lowercase letters and digits. It becomes the one shown in examples.\ndelete    Stops answering to NAME: jobs that still name it wait for a runner that never comes. The last one stays.\nignore    Says nothing more of jobs that wait for NAME, a label you removed: for one that another workspace, or\n          other runners, take the jobs of. To undo it, add the label and remove it again."),
    ("name", "  superci name retrieve\n  superci name update NAME",
        "What your workspace is called where people read it: the dashboard's header, the GitHub App's name for an organization\nadded from then on, and what a job's page says when it could not be run. SuperCI unless you name it.\n\nupdate    Calls it NAME (\"AcmeCI\", \"Acme CI\"): 2 to 24 letters, digits, spaces and dashes. `SuperCI` puts it back.\n          The command stays `superci`; what workflows name is `superci labels`."),
    ("queues", "  superci queues list\n  superci queues retrieve NAME\n  superci queues create NAME [--max-cpu=N] [--max-minutes=N] [--max-jobs=N] [--monthly-usd=N|free] [--daily-usd=N] [--repos=OWNER/REPO,…]\n                       [--branches=main,…] [--tags='v*',…] [--events=push,…] [--workflows=.github/workflows/X.yml,…]\n                       [--forks=refuse|allow] [--pins=OWNER/REPO,…] [--placement=order|auto]\n                       [--minute-usd=N] [--default]\n  superci queues update NAME [the same; none clears one] [--name=NEW] [--default]\n  superci queues delete NAME --confirm",
        "Where jobs go: each queue has its runners in order, the machine a label leaves unsaid, its limits, and who may use\nit. A job names its queue in its label (`runs-on: superci/queue=release`); one that names none (or queue=default)\ngoes to the default queue, `standard` unless another is made the default. The default queue's runners are the order on\nRouting.\n\nIts runners, in order (the first that can run a job takes it), are `superci runners order … --queue=NAME`; its\nmachine, `superci machine update … --queue=NAME`.\n\n--max-cpu     The largest machine a label may ask for in it; --max-minutes the longest a job may run.\n--max-jobs    How many of its jobs run at once: the next waits.\n--monthly-usd, --daily-usd  The most its jobs may spend on machines. At it, only what costs nothing runs: your own\n              computers and free minutes. (Nor does a machine start that could cost more over the queue's longest\n              job than is left of a day's limit.) free, for the month: nothing at all, each provider within what it\n              gives for free.\n--repos, --branches, --tags, --events, --workflows  Who may use it, read from GitHub's own record of the job's run (all\n              must hold; `*` stands for anything). A queue with any refuses pull_request_target, workflow_run and\n              issue_comment runs.\n--forks       refuse (unless set) or allow forks' pull requests.\n--pins        Repositories that run in this queue and no other, whatever their labels say (`acme/eu-app`, `acme/*`).\n--placement   order (unless set): the first of its runners with room takes a job. auto: of those its order allows, the one\n              where the job would come to least, its machine's cost and its minutes (to start, and its slower runs) at\n              --minute-usd each (unless set, $0.05). From its own past runs, those of this CI's jobs, and the benchmarks;\n              with nothing known, the order. Each job says why.\n--default     Make it the queue jobs that name none go to.\n\nA queue with rules checks each job before its first step: the runner asks the control plane whether the job GitHub\ngave it may run there, and one that may not fails saying why."),
    ("machine", "  superci machine retrieve [--queue=NAME]\n  superci machine update [--queue=NAME] [--cpu=N] [--ram=GB] [--disk=GB] [--disk-speed=MIBS] [--disk-iops=N] [--arch=x64|arm64]\n                         [--os=linux|windows] [--image=ubuntu26|ubuntu24|NAME] [--gpu=any|NAME] [--family=m8a+r8a] [--scratch=ramdisk|localdisk]\n                         [--provider=PROVIDER] [--region=REGION] [--spot=true|false] [--docker-cache=true|false] [--nested-virt=true]",
        "The default queue's machine: what `runs-on: superci` alone gets (`superci help queues`); --queue=NAME, another queue's. A job's label says another with the same keys, as key=value pairs\nafter its name: `superci/cpu=8/arch=arm64`. What a label leaves out is the default machine's.\n\nEach flag is a key (see superci.dev/docs/labels). `--KEY=default` leaves one to each provider's standard again.\n\n--disk-speed  On AWS a disk's speed follows the machine's size (31.25 MiB a second for each CPU, up to 1,000; the\n              extra is in a job's price). 125 is what AWS includes at no extra price; a number sets it (125 to\n              2000).\n--spot        false: never a spot machine. --scratch: a job's files in memory or on a machine's own disk.\n--family      Only these AWS machine families. --provider: only this provider.\n--region      Only this AWS region (us-east-1): AWS's runners that start machines there, no other provider.\n--docker-cache  false: Docker as it comes, no images from the cache or kept for it; true: from the cache from a\n              job's start, even one whose last run used no images (Ubuntu 26.04 machines).\n--nested-virt  true: only machines whose jobs can start VMs of their own (/dev/kvm: Android's emulator,\n              Firecracker): Cloudflare, GitHub's x64 Linux runners, Boat, computers that say so. AWS and Modal give none."),
    ("limits", "  superci limits retrieve\n  superci limits update [--max-cpu=N] [--max-hours=N] [--monthly-usd=N|free|none] [--daily-usd=N|none]",
        "--monthly-usd The most the CI may spend on machines in a month, all providers together (no limit unless set).\n              At it, only what costs nothing runs, until next month or a higher limit: your own computers and free\n              minutes. free: nothing at all, each provider within what it gives for free. A cloud account's own\n              limit is `superci accounts update aws --monthly-usd=N`; a provider's, `superci runners update`.\n--daily-usd   The same for a day (UTC): a day that runs away stops that day.\n--max-cpu     The largest machine a label may ask for (32 unless set). A label asking for more is refused.\n--max-hours   The longest a job may run: its machine is ended after this (6 unless set, as on GitHub's own runners;\n              120 at most). Whatever is set, a machine on Cloudflare lives 6 hours at most and one on Modal 24. A\n              workflow's timeout-minutes ends a job sooner."),
    ("public_repos", "  superci public_repos list\n  superci public_repos create OWNER/REPO\n  superci public_repos delete OWNER/REPO",
        "Public repositories allowed to run here. Jobs from public repositories are refused unless the repository is allowed.\nEven then, a fork's pull request and `pull_request_target` runs are refused."),
    ("runner_images", "  superci runner_images list\n  superci runner_images create NAME --reference=REGISTRY/IMAGE:TAG [--modal-secret=SECRET]\n  superci runner_images update NAME [--reference=REGISTRY/IMAGE:TAG] [--modal-secret=SECRET|--modal-secret=]\n  superci runner_images delete NAME",
        "Images of your own for jobs on Modal, with a repository's tools in them already: a job names one by its name in its\nlabel (`runs-on: superci/image=NAME`) and its sandbox starts from it in place of GitHub's runner image. Other providers\nrefuse such a job, saying why. A label is split at each /, so it says the name; the control plane keeps the address.\n\ncreate    NAME: 2 to 32 lowercase letters, digits and dashes (not beginning with ubuntu). --reference: where the image\n          is, as `docker pull` takes it. Make it FROM ghcr.io/actions/actions-runner: GitHub's runner\n          (/home/runner/run.sh) starts the job, and a job whose image has none fails, saying so. Modal keeps an\n          image by its address and does not fetch a tag pushed again: give each build a tag of its own, or its\n          digest (…@sha256:…). A public image needs nothing more. For a private registry, --modal-secret names a\n          Secret with REGISTRY_USERNAME and REGISTRY_PASSWORD (for ghcr.io, a token that reads packages), in each\n          Modal workspace that runs jobs (each reads its own); only its name is kept here.\nupdate    The same name, a new --reference (a new build's tag) or --modal-secret (empty: none), in one change:\n          a job that names it starts from the new image, and none finds the name missing meanwhile. What it does\n          not say stays as it is. A name there is not is refused.\ndelete    Jobs that still name it fail, saying so."),
    ("connections", "  superci connections list\n  superci connections create github OWNER [--host=https://github.example.com]\n  superci connections create gitlab --url=https://gitlab.com [--gitlab=ID|new]\n  superci connections create gitea --url=https://git.example.com\n  superci connections delete github OWNER --confirm\n  superci connections delete gitlab [ID] --confirm\n  superci connections delete gitea [ID] --confirm",
        "Where jobs come from: the GitHub accounts, the GitLabs and the Giteas connected.\n\nlist      Each GitHub account with where its App is installed, each GitLab and each Gitea.\ncreate    github: opens GitHub in the browser, where a person creates the App for OWNER (an organization, or your\n          own name) and chooses its repositories. GitHub offers that nowhere else. It ends when the App is\n          installed. --host: a GitHub Enterprise Server, or GitHub Enterprise Cloud with data residency.\n          gitlab: the token is read from SUPERCI_GITLAB_TOKEN (--token-env=NAME for another variable): a project,\n          group or personal access token with the scopes api, create_runner and manage_runner. It goes to your\n          control plane and is not kept on this machine. --gitlab=new: a further connection beside the first.\n          gitea: the token is read from SUPERCI_GITEA_TOKEN (--token-env=NAME for another variable): an access\n          token with the scopes write:repository and read:user, of a person who is an administrator of the\n          repositories. Gitea 1.26.2 or newer. It goes to your control plane too. Its jobs run on AWS and on\n          your own computers, on Linux, for now.\ndelete    github: a further organization; its App is uninstalled and forgotten (the first one goes with\n          `superci leave`). gitlab: its projects stop sending jobs here, and its token is forgotten.\n          gitea: the same of its repositories."),
    ("deliveries", "  superci deliveries list\n  superci deliveries retrieve ID",
        "What GitHub says of the events it sent your control plane lately: for a job that never got a machine.\n\nlist      The newest hundred: when, what (a job queued, begun, ended), and how it was answered. A job that is in no\n          line was never sent by GitHub; the control plane finds such jobs by asking, within a few minutes.\nretrieve  One of them, with the job it was about, the address it was sent to and what was answered."),
    ("projects", "  superci projects list [--gitlab=ID]\n  superci projects update PROJECT_ID --enabled=true|false [--gitlab=ID]\n  superci projects update --all --enabled=true [--gitlab=ID]",
        "The projects a GitLab connection's token reaches (on GitHub, repositories are chosen where the App is installed).\n\nlist      Each with its id and whether its jobs come here.\nupdate    --enabled=true: the project's jobs with `tags: [superci]` run here from then on."),
    ("accounts", "  superci accounts list\n  superci accounts retrieve aws [--account=ID]\n  superci accounts update ACCOUNT [--monthly-usd=N|free|none] [--daily-usd=N|none] [--plan=ID|none]\n                                  [--aws-budget=none|emails|stops|lift] [--email=ADDRESS]",
        "list      The cloud accounts signed in to: each cloud, its account, and who is signed in.\nupdate    The most an account (aws, cloudflare, modal, daytona, e2b, freestyle, blaxel,\n          gaara-sandboxes, or a further one by its word) may spend on machines in a month\n          and in a day (UTC), its runners together (`none` lifts one). At a limit, jobs go to the providers of other accounts in the\n          order. The whole CI's limits are `superci limits update`.\n          --plan: the account's plan with its provider (its id, as in the provider's file), so its month's bill\n          is estimated with the plan's own fee; nothing is routed by it, but E2B's says how long a job\n          may run there (an hour, a day on `pro`).\n          --aws-budget: a budget in the AWS account itself for the monthly limit, made with your sign-in (the\n          control plane gets no permission for it). AWS counts the account's real bill, all of it and hours late.\n          emails: AWS writes to --email at 80% and at 100%. stops: that, and at 100% AWS refuses new machines to\n          the control plane until the next month. lift: takes that refusal off now. none: removes all of it.\nretrieve  What an AWS account allows of what SuperCI does there: the regions, spot and on-demand machines, how many\n          vCPUs it may run at once, and whether the image jobs run on is published there. It is asked with reads and\n          dry runs only: nothing is made, started or changed. An account in an AWS organization can be held to some\n          regions or kept from spot by the organization's policies, which nothing inside the account lifts; this\n          says so, with the policy and whose it is. --account: which, when signed in to several."),
    ("usage", "  superci usage retrieve [--period=day|week|month]",
        "What jobs used in the last 24 hours (day, unless given), 7 days or 30 days: how many ran, their machines' minutes and\nthe minutes GitHub would bill (each job rounded up to a minute), what they cost, and what the code host's own runners\nof the same sizes would have charged (GitLab's counted by the second, as it counts them)."),
    ("artifacts", "  superci artifacts list --run=ID\n  superci artifacts retrieve NAME --run=ID [--out=DIR]",
        "What a run from a computer's jobs kept with upload-artifact, kept for a day. (A run of GitHub's keeps its artifacts at\nGitHub: `gh run download`.)\n\nlist      Each artifact's name and size.\nretrieve  Fetches one and unpacks it into DIR (./NAME unless given), as download-artifact would."),
    ("caches", "  superci caches retrieve\n  superci caches list [--repo=OWNER/NAME]\n  superci caches update [--enabled=true|false] [--size-gb=N] [--days=N] [--images=true|false]\n  superci caches delete --repo=OWNER/NAME [KEY] [--scope=REF] --confirm",
        "GitHub's cache for jobs on AWS, kept in a bucket of your control plane's in your account, in each region its machines\nrun in. Workflows do not change: actions/cache, the setup actions' caches and Docker's type=gha reach it as they reach\nGitHub's. A job reads and writes what GitHub would let it (a pull request writes only its own branch's).\n\nretrieve  Whether it is on, what it keeps, and each repository with what it keeps now.\nlist      Each repository with its entries and size; --repo: that repository's entries (key, branch, size, last use).\nupdate    --enabled=false: jobs use GitHub's own cache. --size-gb: what one repository keeps at most (25 unless set;\n          the least recently used go first). --days: how long an entry may go unused (7 unless set). An entry saved 30\n          days ago is saved anew whatever its use. --images=false: Docker pulls every image as it always has (they are\n          kept for each job's next run on Ubuntu 26.04 machines unless turned off).\ndelete    Takes a repository's entries out, all of them or KEY's (--scope: on that branch only, as refs/heads/main)."),
    ("secrets", "  superci secrets list\n  superci secrets create NAME [--repo=OWNER/NAME] [--branch=PATTERN] [--workflow=PATTERN] [--environment=NAME]\n  superci secrets update NAME [the same]\n  superci secrets delete NAME [the same] --confirm",
        "Secrets kept for runs from a computer (`superci runs create`), as a repository's secrets are kept for its runs on\nGitHub. A run gets the ones its workflows name (${{ secrets.NAME }}) and nothing else; one it names that is not kept is\nempty, as on GitHub, and said before its jobs start. Jobs GitHub sends keep getting GitHub's own secrets.\n\nThey are written with this computer's sign-in into your control plane's own cloud (SSM on AWS, the Worker's secrets\non Cloudflare, a Dict on Modal) and are never read back out: `list` says names, where each may be used, when it was\nset and last given to a run, and who started that run. A run key (`superci keys create NAME --runs`) starts runs\nthat get them; nothing but a computer signed in changes them.\n\ncreate    Keeps NAME (letters, digits and _; not GITHUB_…), its value typed hidden when asked in a terminal, else read from\n          stdin or the variable --value-env names, never from the command (`printf %s \"$NPM_TOKEN\" | superci secrets create NPM_TOKEN`).\n          4 KB at most. --repo, --branch, --workflow (a file's name or path) and --environment (a job's\n          environment:) narrow where it may be used; patterns are GitHub's (release/*). The same name may be kept\n          for several scopes: a job gets the narrowest (an environment's, then a repository's, a workflow's, a\n          branch's). A value given with the run (--secret=NAME=VALUE) wins over all of them.\nupdate    A new value for NAME as kept for that scope.\ndelete    Takes it out."),
    ("hosts", "  superci hosts approve CODE [--runner=WORD]\n  superci hosts list\n  superci hosts retrieve ID\n  superci hosts update ID --clear-caches\n  superci hosts delete ID --confirm",
        "Your own computers as runners: each job in a fresh VM of its own. On the computer, `superci-host serve\n--plane=URL` (a small program of its own) shows a code; approve it here.\n\napprove   Lets a computer showing CODE join --runner (the CI's only runner of computers unless several; made, as\n          `computers`, when there is none).\nlist      The computers joined, those waiting with a code, and which jobs go past them (a Mac runs arm64 jobs, and\n          `runs-on: superci` alone asks for x64), with what changes it.\nupdate    --clear-caches: empties its jobs' caches and Docker Hub's layers kept on it.\ndelete    Takes one out: its key ends at once."),
    ("keys", "  superci keys list\n  superci keys create NAME [--days=30] [--runs]\n  superci keys delete NAME",
        "Read keys and run keys, for a coding agent or a script. (Each device that looks after the CI has a key of its own,\nits device key, listed here too.)\n\ncreate    Makes a read key and shows it once. With it and the control plane's address, anything that looks works with no\n          sign-in on that machine, and nothing can be changed:\n            SUPERCI_PLANE=https://… SUPERCI_KEY=superci_read_… superci jobs list\n          Only the key's SHA-256 is kept, in your control plane. It ends by itself (30 days unless --days says\n          otherwise, 366 at most).\n          With --runs, a run key: it also starts runs from a computer (`superci runs create`), and nothing else. Its jobs keep\n          to this control plane's limits, as every job does (`superci limits`). For a coding agent that should run the\n          tests without pushing and without your sign-in.\ndelete    Ends one at once: a read or run key by its name, a computer key by its DEVICE_KEY_… name, a person's by its id.\n\nOn a computer that joined a team's CI (`superci join`), keys are yours: they do what you may, and end when you leave."),
    ("sign_ins", "  superci sign_ins list\n  superci sign_ins create github OWNER [--host=https://github.example.com]\n  superci sign_ins create gitlab|gitea --url=https://git.example.com --client-id=ID\n  superci sign_ins delete github|gitlab|gitea --confirm",
        "What people sign in to the control plane on your own server with, from their own computers (`superci join URL`, no code\nneeded). It says who they are; what each may do is their role (`superci people`), and nobody comes in who was not added.\n\nlist      What there is to sign in with.\ncreate    github: opens GitHub in the browser, where a person creates an App for OWNER that only says who signs in.\n          gitlab, gitea: an application added there, whose redirect URI is the control plane's address and\n          /signin/done. Its secret is read from SUPERCI_CLIENT_SECRET (--secret-env=NAME for another variable).\ndelete    Nobody signs in with it any more. Who did stays in, until they are removed."),
    ("join", "  superci join URL                  Works in your team's CI from this computer, as you (URL: its dashboard, or its\n                                    control plane on your own server).\n  superci join URL --code=CODE      Looks after the control plane on your own server (URL: its address).",
        "It opens the browser for you to sign in (--with=github, gitlab or gitea, where there are several), or shows a code and\nopens the page to approve it on. From then on superci works here with what you may do there (look,\nstart runs, change settings), with no sign-in to any cloud. It lasts 90 days at most; the same command again renews it.\nThe CI gets a workspace of its own on this computer, called as it is. `superci logout` leaves it.\n\n  --no-browser      Prints the page's address without opening it.\n  --workspace=ID    The workspace it goes into: a new one, or one with nothing in it.\n\nWhere a team has no dashboard at an address, URL is its control plane's, and whoever looks after it approves the code\n(`superci people approve CODE --as=ID`).\n\nWith --code, this computer looks after the control plane at URL itself, which runs on a server of your own: its program\nprints the code as it first starts, and `superci-control-plane code` prints another. Each is good once, for an hour. Its\ndashboard opens here then (--no-browser: it does not)."),
    ("people", "  superci people list\n  superci people create github|gitlab|gitea|tailscale LOGIN --role=viewer|operator|admin\n  superci people update ID --role=viewer|operator|admin|none\n  superci people update github:acme --owners=ROLE --members=ROLE\n  superci people delete ID --confirm\n  superci people approve CODE --as=ID [--days=N]",
        "The people of a CI and what each may do: a viewer looks; an operator also cancels, clears and starts runs; an admin\nchanges everything. They sign in to the team's dashboard (`superci server`), and work from their own\ncomputers with `superci join URL`.\n\nlist      Who is in, with their ids, and who comes in by themselves.\ncreate    Adds someone before they first sign in, by what they are called there.\nupdate    Someone's role (none keeps them out, and ends their keys); or, for an organization or group people come in\n          from by themselves, what its owners and its members may do.\ndelete    Removes someone who was added here: their keys and computers end.\napprove   Lets the computer that shows CODE work as one of them. From a computer that looks after the CI, for a team\n          with no dashboard at an address; on one, each approves their own."),
    ("images", "  superci images list [--account=ID]\n  superci images retrieve NAME\n  superci images build NAME\n  superci images shell NAME\n  superci images update NAME\n  superci images delete NAME --confirm\n  superci images create REGION [--kind=KIND] [--from=REGION:IMAGE] [--account=ID]\n  superci images update REGION [--kind=KIND] [--account=ID]\n  superci images delete REGION [--kind=KIND] --confirm [--account=ID]",
        "The images jobs run in: those made of your repositories' folders, and the one AWS machines start from.\n\nAn image of your own is a folder in git with a Dockerfile, .github/images/ios/ (GitLab: .gitlab/images/ios/), whose\nfirst line is one of SuperCI's: FROM superci/ubuntu-26.04, superci/xcode-27.3, superci/windows-2025. A job names it:\n  runs-on: superci/os=macos/image=ios\nIt gets the image of its own commit, made by the first job that needs it and kept for the others.\n\nlist      Each image, whose it is, where it is kept, its size and when it was last used; then each region the AWS\n          account can use: whether AWS's image is published there, or your own copy is.\nretrieve  One image: each place it is kept, how many versions, how long it took. For one of SuperCI's own\n          (xcode-27.3): its Dockerfile.\nbuild     Builds the folder as it is on this computer, before any push, with superci-host (`superci hosts`). A line\n          that fails is said with its error; the lines before it are kept for the next try. Linux on Linux or a Mac,\n          macOS on a Mac; for Windows `superci runs create` runs the workflow with your files.\nshell     A shell in the image, or in the build that failed. What you do there is thrown away.\nupdate    NAME: the next job that names it makes it again.\ndelete    NAME: deletes what is kept of it everywhere. A job that names it makes it again.\n\nAn image several repositories have a folder for is said with its repository: acme/app:ios.\n\nThe image AWS machines start from (GitHub's own runner image, published for AWS by RunsOn in most regions), by\nregion:\n\ncreate    Copies the image into a region it is not published in, so that jobs can start there. Where to copy\n          from is read from its maker's public list; --from names a region and an image instead. AWS takes about\n          ten minutes. The copy is kept in your account's storage there (about $1.50 a month).\nupdate    Copies the newest build in, where your copy is of an older one (its maker builds the image anew every\n          week or two; `list` says when one is out). Jobs start from the older copy until the new one is\n          there; the older one is then removed.\ndelete    Removes your copies from a region, with their storage.\n\nThe image is one of several kinds: an Ubuntu for x64 or arm64, one with a GPU's drivers, Windows. These work on\nthe kind jobs run on unless they ask for another (`runs-on: superci`), or on the one --kind names\n(ubuntu26-full-arm64). Adding a region that lacks the image (Runners, `superci runners update --regions`) copies\nit in, and an update of the control plane copies the build it uses of each kind you have copies of. A job that asks\nfor a kind a region lacks runs elsewhere, or waits when it names the region, saying the command that copies it in.\nThe control plane itself makes and removes no copies."),
    ("xcodes", "  superci xcodes list\n  superci xcodes retry VERSION",
        "The Xcodes your own Macs have, and those jobs ask for that one lacks. An Xcode comes from Apple, to somebody who\nsigns in there: SuperCI says which is missing, where, what waits for it and where to get it, and takes it from the\nMac's Applications (on the Mac: `superci-host xcodes add FILE`, or SuperCI for Mac).\n\nlist      Each, with the Macs that have it or lack it, and the jobs that wait for it, were stopped for want of it, or\n          ran elsewhere this week.\nretry     Runs the jobs again that a Mac stopped for want of VERSION, once one has it."),
    ("workspaces", "  superci workspaces list\n  superci workspaces create NAME\n  superci workspaces update ID --id=NEW\n  superci workspaces update ID --plane=PLANE\n  superci workspaces delete ID --confirm",
        "A workspace has its own sign-ins to its clouds, and through them its own control plane, runners and repositories.\nNothing of one is seen from another. There is one (`default`) until you make more. With several, a command says\nwhich, by its id: --workspace=ID, or SUPERCI_WORKSPACE=ID for a whole terminal. A command that names none stops\nand lists them.\n\ncreate    Makes an empty one called NAME (AcmeCI, Build Farm), which its CI is called too. Its id is made from the\n          name (acmeci, build-farm). Then `superci login --workspace=ID`.\nupdate    Gives one another id. What it is called is `superci name update`.\ndelete    Signs it out and forgets it on this machine. Nothing in its clouds is deleted: its control plane and\n          runners keep working (`superci leave --workspace=ID --confirm` stops them first)."),
    ("leave", "  superci leave --confirm           Stops using SuperCI: what it made in your clouds is deleted.",
        "Your code hosts stop sending jobs, then the control plane is deleted with what was made for it, and with it the\nones that serve nothing. Another one that serves a code host of its own is left as it is: `--plane=ID` stops that\none by itself. The GitHub App itself is deleted on GitHub; change `runs-on` back in your workflows,\ntaking out any route job, first.\nWith several workspaces it takes --workspace=ID on the command itself, never from SUPERCI_WORKSPACE."),
];

const FLAGS: &str = "  --param=value      What an operation takes (also `--param value`). An id or a name comes before the flags.
  --workspace=ID     Which workspace, when several are kept on this machine (see `superci help workspaces`).
  --json             One JSON object: what was done or read, or \"error\" with \"needs\" (the command a person runs first).
  --dry-run          Checks a change and says what it would do, without doing it.
  --confirm          Needed by what deletes something, or changes what jobs run on. Nothing is asked in the terminal but a secret's value.

Status: 0 done · 1 failed · 2 not a command, or not a whole one · 3 a person is needed first (see \"needs\").";

/// `superci help`, `superci help RESOURCE`, `superci RESOURCE --help`, and a resource alone.
pub fn help(topic: &str) -> String {
    match HELP.iter().find(|(word, ..)| *word == topic) {
        Some((word, usage, more)) => {
            // (A list a filter takes: its keys, from its records' own fields.)
            let keys = match *word { "jobs" => Some(superci_core::records::JOB_FIELDS), "runs" => Some(superci_core::records::RUN_FIELDS), _ => None };
            let keys = keys.map(|k| format!("\n\nWhat --filter takes ({word} list):\n{}", superci_core::filter::help(k))).unwrap_or_default();
            format!("{usage}\n\n{more}{keys}\n\n{FLAGS}")
        }
        None => {
            let group = |words: &[&str]| HELP.iter().filter(|(w, ..)| words.contains(w)).map(|(_, usage, _)| *usage).collect::<Vec<_>>().join("\n");
            format!("SuperCI — GitHub Actions and GitLab CI jobs on your own clouds

  superci <resource> <operation> [id] [--param=value]

{}

Jobs:
{}

Control plane:
{}

Runners:
{}

Repositories:
{}

People:
{}

Coding agents and scripts:
{}

Workspaces:
{}

{}

  superci help RESOURCE             More about one (also: superci RESOURCE --help).

{FLAGS}
SuperCI keeps its own sign-ins in ~/.superci (SUPERCI_HOME to put it elsewhere), by workspace, and reads no other
tool's. On a machine with no browser, a sign-in can be given by name: SUPERCI_CLOUDFLARE_TOKEN, SUPERCI_MODAL_TOKEN_ID and
SUPERCI_MODAL_TOKEN_SECRET.", group(&["dashboard", "login", "logout", "status"]), group(&["jobs", "runs", "secrets", "artifacts", "usage"]), group(&["planes"]), group(&["runners", "queues", "accounts", "hosts", "images", "xcodes", "runner_images", "labels", "name", "machine", "limits", "caches"]),
                group(&["connections", "deliveries", "projects", "public_repos", "workflows", "repositories"]), group(&["server", "join", "sign_ins", "people"]), group(&["keys"]), group(&["workspaces"]), group(&["leave"]))
        }
    }
}

/// How a command did not do its thing: it was not a whole command (its resource's help follows), it would delete
/// something and was not told to, or it failed.
#[derive(Debug, PartialEq)]
/// A command that failed: not a whole command (its help follows), a change not confirmed, or one that failed, with what
/// it read on the way when there is that (a run that ended in failure, with its jobs), for `--json`.
pub enum Fail { Usage(String), Unconfirmed(String), Failed(String), Ended(String, Value) }

impl From<String> for Fail { fn from(e: String) -> Self { Fail::Failed(e) } }
impl From<&str> for Fail { fn from(e: &str) -> Self { Fail::Failed(e.to_string()) } }

impl Fail {
    pub fn said(&self) -> &str { match self { Fail::Usage(e) | Fail::Unconfirmed(e) | Fail::Failed(e) | Fail::Ended(e, _) => e } }
}

type Result<T> = std::result::Result<T, Fail>;

fn usage<T>(say: impl Into<String>) -> Result<T> { Err(Fail::Usage(say.into())) }

/// A run followed to its end: done when it succeeded, else a failure with what was read of it.
fn ended(done: Done) -> Result<Done> { if done.data["ok"] == false { Err(Fail::Ended(done.said.join("\n"), done.data)) } else { Ok(done) } }

/// What was typed: words, and flags with their values (`--region us-east-1`, `--region=us-east-1`; a flag given
/// twice keeps both).
pub struct Args { pub words: Vec<String>, flags: HashMap<String, Vec<String>> }

/// Flags that stand alone; every other flag takes the word after it.
const SWITCHES: [&str; 17] = ["route-job", "default", "json", "confirm", "dry-run", "no-browser", "all", "only-here", "stop-jobs", "help", "version", "add", "runs", "quiet", "detach", "tests", "clear-caches"];
const VALUES: [&str; 95] = ["with", "client-id", "secret-env", "gitea", "code", "token", "without", "role", "owners", "members", "as", "by", "listen", "plan", "placement", "minute-usd", "nested-virt", "runner", "routed", "runners", "rows", "queue", "pins", "max-minutes", "repos", "branches", "tags", "events", "workflows", "forks", "filter", "limit", "after", "kind", "reference", "modal-secret", "label", "input", "event-payload", "docker-cache", "branch", "environment", "value-env", "images", "header", "extra-disk", "user-data", "period", "run", "out", "repo", "scope", "size-gb", "secret", "var", "workflow", "job", "event", "disk-speed", "workspace", "id", "from", "daily-usd", "aws-budget", "email", "enabled", "spot", "disk-iops", "gpu", "family", "scratch", "provider", "max-hours", "days", "bytes", "region", "account", "name", "plane", "host", "url", "gitlab", "max-jobs", "monthly-usd", "regions", "networks", "location", "image", "cpu", "ram", "disk", "arch", "os", "max-cpu", "token-env"];

impl Args {
    pub fn parse(raw: &[String]) -> Result<Args> {
        let (mut words, mut flags) = (vec![], HashMap::<String, Vec<String>>::new());
        let mut it = raw.iter();
        while let Some(a) = it.next() {
            let Some(flag) = a.strip_prefix("--") else {
                if a == "-h" { flags.entry("help".into()).or_default(); } else if a == "-V" { flags.entry("version".into()).or_default(); }
                else if a.starts_with('-') && a.len() > 1 { return usage(format!("{a} is not a flag of superci")) } else { words.push(a.clone()) }
                continue
            };
            let (name, given) = match flag.split_once('=') { Some((n, v)) => (n, Some(v.to_string())), None => (flag, None) };
            if SWITCHES.contains(&name) { flags.entry(name.into()).or_default(); }
            else if VALUES.contains(&name) {
                let value = match given { Some(v) => v, None => match it.next() { Some(v) => v.clone(), None => return usage(format!("--{name} needs a value")) } };
                flags.entry(name.into()).or_default().push(value);
            } else { return usage(format!("--{name} is not a flag of superci")) }
        }
        Ok(Args { words, flags })
    }
    pub fn has(&self, flag: &str) -> bool { self.flags.contains_key(flag) }
    fn get(&self, flag: &str) -> Option<&str> { self.flags.get(flag).and_then(|v| v.last()).map(String::as_str) }
    fn all(&self, flag: &str) -> Vec<&str> { self.flags.get(flag).map(|v| v.iter().map(String::as_str).collect()).unwrap_or_default() }
    pub fn word(&self, i: usize) -> &str { self.words.get(i).map(String::as_str).unwrap_or("") }
}

/// What a command did or read: lines for a person, and the same as data.
pub struct Done { pub said: Vec<String>, pub data: Value }

/// How a command marks a line a job wrote among its steps: printed as it is, with nothing added.
pub const JOB_LINE: &str = "\u{1}";

impl Done {
    /// (Each caller has a line to say: a command that changes something says what changed.)
    fn said(line: impl Into<String>) -> Done { let line = line.into(); Done { data: json!({ "ok": true, "said": line }), said: vec![line] } }
}

/// The command a person runs first, when that is what an error asks for.
/// A control plane on a newer version than this SuperCI: an update from here would put the older one back.
pub fn newer_plane(version: &str) -> String {
    format!("The control plane runs SuperCI {version}, newer than this one ({DASHBOARD_VERSION}): updating it from here would put the older version back. Update SuperCI first (npx @superci/cli@{version}), then update the control plane if it asks.")
}

pub fn needs(error: &str) -> Option<String> {
    // (A team's CI joined from here: asked for again, or done where its clouds are signed in to. See `store::Joined`.)
    if let Some((again, _)) = error.split_once("Ask again: `").and_then(|(_, rest)| rest.split_once('`')) { return Some(again.to_string()) }
    if error.contains("(`superci dashboard` opens it)") { return Some("superci dashboard".into()) }
    sign_in_needed(error).map(str::to_string)
}

/// The sign-in an error asks for.
fn sign_in_needed(error: &str) -> Option<&'static str> {
    if error == NOT_SIGNED_IN { return Some("superci login") }
    let has = |words: &[&str]| words.iter().any(|w| error.contains(w));
    if error == sign_in_ended("aws") || has(&["Sign in with AWS", "Your AWS sign-in has ended", "ExpiredToken", "RequestExpired"]) { return Some("superci login aws") }
    if has(&["Sign in with Cloudflare", "Cloudflare sign-in expired", "Cloudflare sign-in has expired"]) { return Some("superci login cloudflare") }
    if has(&["Sign in with Modal", "Modal sign-in is no longer accepted", "Modal no longer accepts"]) { return Some("superci login modal") }
    if has(&["Sign in where this control plane runs", "sign in where it runs", "needs SuperCI's own sign-in"]) { return Some("superci login") }
    None
}

const CLOUDS: [&str; 3] = ["aws", "cloudflare", "modal"];
const NO_PLANE: &str = "There is no control plane yet. Set one up: `superci planes create aws --region=us-east-1` (or cloudflare, or modal).";

const ONLY_READS: &str = "SUPERCI_KEY only reads. A change needs SuperCI's own sign-in on this machine: `superci login`, or `superci join` at the address of your team's dashboard.";

thread_local! {
    /// The workspace this command is in (see `enter`). None: nothing is kept for it (no home folder, or a key that
    /// only reads, given by name, is all it uses).
    static IN: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// One workspace, or several with none named.
enum Which { One(Option<String>), Several(Vec<String>) }

/// Which workspace a command is in: `--workspace=NAME`, then SUPERCI_WORKSPACE (not for `flag_only`: what deletes
/// everything takes it from the command itself); with neither, the only one. A name that is none of those kept here
/// stops the command and never falls through to another.
fn which_workspace(args: &Args, flag_only: bool) -> Result<Which> {
    let Some(root) = store::root() else { return Ok(Which::One(None)) };
    let var = std::env::var("SUPERCI_WORKSPACE").ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).filter(|_| !flag_only);
    let (named, by) = match args.get("workspace").map(str::trim).filter(|w| !w.is_empty()) { Some(w) => (Some(w.to_string()), "--workspace"), None => (var, "SUPERCI_WORKSPACE") };
    match store::which(&root, named.as_deref()) {
        Ok(name) if named.is_none() || store::kept_here(&root, &name) => Ok(Which::One(Some(name))),
        Ok(name) => {
            let all = store::workspaces_in(&root);
            let here = if all.is_empty() { "the only one is default".to_string() } else { format!("here: {}", all.join(", ")) };
            Err(Fail::Failed(format!("{by} names the workspace {name}, and none is called that on this machine ({here}). Nothing was done. `superci workspaces list` lists them.")))
        }
        Err(all) => Ok(Which::Several(all)),
    }
}

fn several_workspaces(all: &[String], flag_only: bool) -> Fail {
    Fail::Failed(format!("{} workspaces are kept on this machine: {}. Say which: --workspace=ID{}. Nothing was done.", all.len(), all.join(", "), if flag_only { " (on this command itself)" } else { " (or SUPERCI_WORKSPACE=ID)" }))
}

/// Puts a command in its workspace, before it does anything. With several and none named it stops and lists them,
/// unless a key that only reads was given by name: that reads its control plane and uses nothing of a workspace.
fn enter(args: &Args) -> Result<()> {
    let flag_only = args.word(0) == "leave";
    let name = match which_workspace(args, flag_only)? {
        Which::One(name) => name,
        Which::Several(_) if given_key().is_some() => None,
        Which::Several(all) => return Err(several_workspaces(&all, flag_only)),
    };
    IN.with(|w| *w.borrow_mut() = name);
    Ok(())
}

fn signed_in() -> Dashboard { Dashboard::signed_in(IN.with(|w| w.borrow().clone()).and_then(|w| store::Store::of(&w))) }

/// A dashboard ready for a change: signed in, its clouds looked in, the control plane in use chosen.
fn ready() -> Result<Dashboard> {
    let mut d = signed_in();
    if d.signed_in_as().is_none() && given_key().is_some() { return Err(ONLY_READS.into()) }
    d.ready()?;
    named_is_in_use(&d)?;
    Ok(d)
}

fn in_use(d: &Dashboard) -> Result<Plane> { Ok(d.plane_in_use().ok_or(NO_PLANE)?) }

thread_local! {
    /// The control plane a command was told to act on (`--plane=ID`, or `SUPERCI_PLANE` with no key), and where that
    /// was said. It is the one the command acts on (`view::name`); checked again where the command is about to act,
    /// so that a name that matches nothing stops it and never falls through to another control plane.
    static NAMED: std::cell::RefCell<Option<(String, &'static str)>> = const { std::cell::RefCell::new(None) };
}

/// Notes what this command names (see `NAMED`).
fn name_plane(args: &Args) {
    let var = |n: &str| std::env::var(n).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let named = match args.get("plane").map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => Some((p.to_string(), "--plane")),
        // With a key the variable is the address that key reads (see `given_key`); alone it names the control plane.
        None if var("SUPERCI_KEY").is_none() => var("SUPERCI_PLANE").map(|p| (p, "SUPERCI_PLANE")),
        None => None,
    };
    crate::view::name(named.as_ref().map(|(p, _)| p.as_str()));
    NAMED.with(|n| *n.borrow_mut() = named);
}

/// Stops a command whose named control plane (its id, or its address) is not the one it would act on.
fn named_is(id: &str, url: &str, place: &str) -> Result<()> {
    let Some((named, by)) = NAMED.with(|n| n.borrow().clone()) else { return Ok(()) };
    if named == id || named.trim_end_matches('/') == url.trim_end_matches('/') { return Ok(()) }
    Err(Fail::Failed(format!("{by} names the control plane {named}, which is not among the control planes here (this would have acted on {id}, {place}). Nothing was done. `superci planes list` lists them.")))
}

fn named_is_in_use(d: &Dashboard) -> Result<()> {
    match d.plane_in_use() { Some(p) => named_is(p.plane_id(), p.url(), &p.place()), None => Ok(()) }
}

/// A dashboard ready to change a setting of the control plane in use (its limits, its order, its keys): as `ready`,
/// without looking through the clouds again when that control plane is known.
fn ready_to_set() -> Result<Dashboard> { let mut d = signed_in(); to_set(&mut d)?; Ok(d) }

/// The same, of a dashboard that has read already. A key that only reads is no sign-in, and is said to be none.
fn to_set(d: &mut Dashboard) -> Result<()> {
    if d.signed_in_as().is_none() && given_key().is_some() { return Err(ONLY_READS.into()) }
    d.ready_for_settings()?;
    named_is_in_use(d)
}

/// A key that only reads, given by name with its control plane's address (SUPERCI_PLANE, SUPERCI_KEY): what a coding
/// agent or a script is handed in place of the sign-ins.
fn given_key() -> Option<(String, String)> {
    let var = |n: &str| std::env::var(n).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    Some((var("SUPERCI_PLANE")?.trim_end_matches('/').to_string(), var("SUPERCI_KEY")?))
}

/// What a command that looks reads: the control plane, and the key it is read with. With a key given by name: that
/// control plane, with no sign-in. Else the one in use, with this machine's key.
/// A job that failed: its runner ran it and it failed, or it never ran (a record swept with an end GitHub told ran
/// elsewhere, as that end says).
fn failed_job(j: &Value) -> bool { j["conclusion"] == "failure" || superci_core::records::job_status(j) == "failed" }

/// What a job's whole log says of its tests (`test_results`), and where its artifacts are: a run from a computer's
/// by name (`superci artifacts retrieve`), a code host's at its run's page.
pub(crate) fn job_tests(v: &PlaneView, key: &str, j: &Value) -> Value {
    let mut tests = match crate::dashboard::whole_log(v.plane.url(), key, j) {
        Ok(log) => serde_json::to_value(crate::test_results::read(&String::from_utf8_lossy(&log))).unwrap_or_default(),
        Err(e) => return json!({ "error": e }),
    };
    // (A failed job none of whose tests is read as failed: what failed is elsewhere in its log.)
    if failed_job(j) && tests["failed"].as_u64().unwrap_or(0) == 0 {
        // (The steps that failed, by name, where the control plane says: a type-check, say.)
        let gl = crate::dashboard::log_which(j);
        let failed: Vec<String> = crate::cloudflare::plane_get(v.plane.url(), key, &format!("/job/log?id={}&steps=1&bytes=1{gl}", j["job_id"])).ok()
            .and_then(|g| g["steps"].as_array().cloned()).unwrap_or_default().iter()
            .filter(|s| s["result"] == "failed" || s["conclusion"] == "failure").filter_map(|s| s["name"].as_str().map(str::to_string)).collect();
        let at = if failed.is_empty() { "a step besides the tests, or a test runner whose lines are not read".to_string() } else { format!("failed: {}", failed.join(", ")) };
        tests["note"] = format!("The job failed, but no test in its log is read as failed ({at}). Its whole log: `superci jobs retrieve {} --out=job.log`", j["job_id"]).into();
        tests["failed_steps"] = failed.into();
    }
    if j["provider"] == "local" {
        let run = j["run_id"].as_u64().unwrap_or_default();
        if let Ok(got) = crate::cloudflare::plane_get(v.plane.url(), key, &format!("/runs/{run}/artifacts")) {
            let names: Vec<Value> = got["artifacts"].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str().map(|n| json!({ "name": n, "fetch": format!("superci artifacts retrieve {n} --run={run}") }))).collect();
            if !names.is_empty() { tests["artifacts"] = names.into() }
        }
    } else if j["provider"].as_str().unwrap_or_default().is_empty() && j["run_id"].as_u64().is_some_and(|r| r > 0) {
        tests["artifacts_at"] = format!("https://github.com/{}/actions/runs/{}#artifacts", j["repo"].as_str().unwrap_or_default(), j["run_id"]).into();
    }
    tests
}

/// A job's tests as a person reads them: the counts, then each failure with the first lines of its error.
fn tests_lines(t: &Value, indent: &str) -> Vec<String> {
    if let Some(e) = t["error"].as_str() { return vec![format!("{indent}Its log could not be read: {e}")] }
    let runners: Vec<&str> = t["runners"].as_array().into_iter().flatten().filter_map(|r| r.as_str()).collect();
    // (Its artifacts are said either way.)
    let mut out = vec![if runners.is_empty() { format!("{indent}No test results in its log (none of Vitest, Jest, Playwright, pytest, cargo or Go said any).") }
        else { format!("{indent}{}", totals_line(t)) }];
    for f in t["failures"].as_array().into_iter().flatten() {
        out.push(format!("{indent}✗ {}{}", f["name"].as_str().unwrap_or_default(), f["file"].as_str().map(|p| format!("  ({p})")).unwrap_or_default()));
        for l in f["error"].as_str().unwrap_or_default().lines() { out.push(format!("{indent}    {l}")) }
    }
    out.splice(1..1, process_lines(t, indent));
    out.extend(ran_lines(t, indent));
    out.extend(expected_lines(t, indent));
    for n in t["notes"].as_array().into_iter().flatten().filter_map(|n| n.as_str()) { out.push(format!("{indent}{n}")) }
    if let Some(note) = t["note"].as_str() { out.push(format!("{indent}{note}")) }
    for a in t["artifacts"].as_array().into_iter().flatten() { out.push(format!("{indent}Artifact {}: `{}`", a["name"].as_str().unwrap_or_default(), a["fetch"].as_str().unwrap_or_default())) }
    if let Some(at) = t["artifacts_at"].as_str() { out.push(format!("{indent}Its artifacts: {at}")) }
    out
}

/// Where a job's log came from and how old its last line is, after it: a running job's log comes in blocks, minutes
/// behind at times ("…its last line 21:18:46 UTC, 12 minutes ago; the job is still running").
pub fn log_said(got: &Value, now: u64) -> Vec<String> {
    let Some(source) = got["source"].as_str() else { return vec![] };
    let last = got["last_line_at"].as_str().and_then(|t| superci_core::aws::parse_iso_ms(&format!("{t}Z")).map(|ms| (t, ms)));
    let age = last.map(|(t, ms)| { let ago = now.saturating_sub(ms) / 1000; format!("; its last line {} UTC, {}", t.get(11..).unwrap_or(t), if ago < 90 { format!("{ago} s ago") } else { format!("{} minutes ago", ago / 60) }) }).unwrap_or_default();
    let running = if got["running"] == true { "; the job is still running (a running job's log comes in blocks, minutes behind at times: `superci jobs retrieve` again for more)" } else { "" };
    vec![format!("(The log is {source}{age}{running}.)")]
}

/// How far the making of a job's image is, before the job itself begins.
pub fn image_said(got: &Value) -> Option<String> {
    let i = &got["image"];
    let name = i["image"].as_str()?;
    if i["over"] == true || got["running"] != true { return None }
    // (Before its first line there is what it is made on: "Downloading macOS from Apple: 16% of 19 GB.")
    let said = i["said"].as_str().unwrap_or_default();
    let line = match i["line"].as_u64() { Some(l) if l > 0 => format!(": line {l} of {}, {said}", i["of"]), _ if !said.is_empty() => format!(". {said}"), _ => String::new() };
    Some(format!("Its image {name} is being made{line}"))
}

/// What a job's tests came to, in a line: "Tests: 0 failed, 65 passed, 2 skipped (playwright), of the passed 3 failed
/// as expected, 1 flaky" (those marked to fail, `test.fail()`, are counted among the passed, as their runner counts them).
pub fn totals_line(t: &Value) -> String {
    let n = |k: &str| t[k].as_u64().unwrap_or(0);
    let runners: Vec<&str> = t["runners"].as_array().into_iter().flatten().filter_map(|r| r.as_str()).collect();
    let mut extra: Vec<String> = vec![];
    if n("failed_as_expected") > 0 { extra.push(format!("{} failed as expected", n("failed_as_expected"))) }
    if n("flaky") > 0 { extra.push(format!("{} flaky", n("flaky"))) }
    format!("Tests: {} failed, {} passed{} ({}){}", n("failed"), n("passed"), if n("skipped") > 0 { format!(", {} skipped", n("skipped")) } else { String::new() }, runners.join(", "),
        if extra.is_empty() { String::new() } else { format!(", of the passed {}", extra.join(", ")) })
}

/// Each process's own counts, where several ran tests at once (`[slot 2] …`).
pub fn process_lines(t: &Value, indent: &str) -> Vec<String> {
    t["by_process"].as_array().into_iter().flatten().map(|p| {
        let n = |k: &str| p[k].as_u64().unwrap_or(0);
        let mut words = vec![format!("{} failed", n("failed")), format!("{} passed", n("passed"))];
        if n("skipped") > 0 { words.push(format!("{} skipped", n("skipped"))) }
        if n("failed_as_expected") > 0 { words.push(format!("{} failed as expected", n("failed_as_expected"))) }
        if n("flaky") > 0 { words.push(format!("{} flaky", n("flaky"))) }
        format!("{indent}  {} {}", p["mark"].as_str().unwrap_or_default(), words.join(", "))
    }).collect()
}

/// The tests that failed as they were marked to (`test.fail()`), each named where the list of what ran does not show
/// them, and what that means: their runner prints no error for them, and passes one that failed for another reason.
/// How long ago a moment was, from now (ms), in words: "just now", "5 min ago", "3 h ago", "2 days ago".
pub fn ago(now: u64, ms: u64) -> String {
    let m = now.saturating_sub(ms) / 60_000;
    match m { 0 => "just now".to_string(), 1..=59 => format!("{m} min ago"), 60..=2879 => format!("{} h ago", m / 60), _ => format!("{} days ago", m / 1440) }
}

pub fn expected_lines(t: &Value, indent: &str) -> Vec<String> {
    let tests = t["failed_as_expected_tests"].as_array().cloned().unwrap_or_default();
    if tests.is_empty() { return vec![] }
    let mut out = vec![];
    let ran = t["ran"].as_array().map(|r| r.len()).unwrap_or(0);
    if ran > 30 {
        out.push(format!("{indent}Failed as expected:"));
        out.extend(tests.iter().map(|r| format!("{indent}  ✓ {}{}", r["name"].as_str().unwrap_or_default(), r["file"].as_str().map(|f| format!("  ({f})")).unwrap_or_default())));
    }
    out.push(format!("{indent}(Marked to fail, as test.fail(): Playwright prints no error for these, and passes one that failed for another reason too.)"));
    out
}

/// The tests that ran, each with how it came out, when there are few enough to read (30 at most; else the counts say it).
pub fn ran_lines(t: &Value, indent: &str) -> Vec<String> {
    let ran = t["ran"].as_array().cloned().unwrap_or_default();
    if ran.is_empty() || ran.len() > 30 { return vec![] }
    let mut out = vec![format!("{indent}What ran:")];
    out.extend(ran.iter().map(|r| {
        let mark = match r["outcome"].as_str().unwrap_or_default() { "passed" => "✓", "failed" => "✗", "skipped" => "–", "flaky" => "✓ (flaky)", "failed as expected" => "✓ (failed as expected)", _ => "·" };
        format!("{indent}  {mark} {}{}", r["name"].as_str().unwrap_or_default(), r["file"].as_str().map(|f| format!("  ({f})")).unwrap_or_default())
    }));
    out
}

fn look(d: &mut Dashboard) -> Result<(PlaneView, String)> {
    let Some((url, key)) = given_key() else {
        let v = d.current()?.ok_or(NO_PLANE)?;
        named_is(v.plane.plane_id(), v.plane.url(), &v.plane.place())?;
        return Ok((answering(v)?, d.key().to_string()))
    };
    // (Or one served on this computer, as tests serve one.)
    if !url.starts_with("https://") && !url.starts_with("http://127.0.0.1:") { return usage("SUPERCI_PLANE is the control plane's address, starting with https:// (`superci status` says it).") }
    let health = crate::cloudflare::health(&url).ok_or("The control plane at SUPERCI_PLANE did not answer.")?;
    let v = crate::view::plane_view(&Plane::Seen { url, plane_id: health["plane"].as_str().unwrap_or_default().to_string() }, Some(&key));
    if v.status.is_none() { return Err("The control plane did not take SUPERCI_KEY: it has ended, was revoked, or is another control plane's (read keys need control plane 0.11.0 or newer).".into()) }
    named_is(v.plane.plane_id(), v.plane.url(), "the one SUPERCI_PLANE and SUPERCI_KEY read")?;
    Ok((v, key))
}

fn view(d: &mut Dashboard) -> Result<PlaneView> { Ok(look(d)?.0) }

/// A control plane that said what it keeps. One that did not stops the command: its silence is never taken for there
/// being nothing, for a default, or for an older version. (Whether anything was changed is not said here: a command may
/// read it again after its change.)
fn answering(v: PlaneView) -> Result<PlaneView> {
    if v.status.is_none() { return Err(format!("The control plane at {} did not answer, so what it keeps is not known. Try again in a moment: `superci status` says whether it answers.", v.plane.url()).into()) }
    Ok(v)
}

/// What the control plane answered about one thing asked for by its id: nothing (`null`) when it has none such, or is
/// from before it was asked so; an error when it did not answer, or could not read it.
fn by_id(got: std::result::Result<Value, String>) -> std::result::Result<Value, String> {
    match got {
        Err(e) if e.starts_with("the control plane did not answer") || e.starts_with("the control plane answered 5") => Err(e),
        got => Ok(got.unwrap_or_default()),
    }
}

/// The images made of the CI's repositories' folders, wherever each is kept, and the control plane's time.
fn own_images(d: &Dashboard) -> Result<(Vec<Value>, u64)> { images_said(d).map(|(all, now, _)| (all, now)) }

/// The same, with the Xcodes its Macs have.
fn images_said(d: &Dashboard) -> Result<(Vec<Value>, u64, Vec<String>)> {
    let got = images_answer(d)?;
    let xcodes = got["xcodes"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect();
    Ok((got["images"].as_array().cloned().unwrap_or_default(), got["now_ms"].as_u64().unwrap_or(0), xcodes))
}

/// What the control plane says of them, and of its Macs' Xcodes.
fn images_answer(d: &Dashboard) -> Result<Value> {
    let (url, key) = plane_asked(d)?;
    Ok(crate::cloudflare::plane_get(&url, &key, "/images").map_err(|e| if e.contains(" 404") { "This control plane is from before images of repositories' folders: `superci planes update`.".to_string() } else { e })?)
}

/// The control plane to read: the one a read key is for, else the one in use here, with this computer's key.
fn plane_asked(d: &Dashboard) -> Result<(String, String)> { Ok(match given_key() { Some(k) => k, None => { let p = in_use(d)?; (p.url().to_string(), d.key().to_string()) } }) }

/// Whether an account named goes to the CI's own AWS runners (it has none yet), from whether its control plane
/// answered and says it has AWS runners. One that did not answer, or was not read, stops the command: never taken as
/// having none.
fn own_aws_first(said: Result<(bool, bool)>) -> Result<bool> {
    match said {
        Ok((true, aws)) => Ok(!aws),
        _ => Err(Fail::Failed("The control plane did not answer whether it has AWS runners yet, which decides where these go. Nothing was made; try again once it answers (`superci status`).".into())),
    }
}

/// What deletes something needs --confirm (said with what it would do); --dry-run needs none.
fn confirmed(args: &Args, what: &str) -> Result<()> { if args.has("confirm") || args.has("dry-run") { Ok(()) } else { Err(Fail::Unconfirmed(format!("This would {what}. Add --confirm to do it, or --dry-run to check it first."))) } }

/// A flag that is true or false (`--enabled=true`). None: not given.
fn truth(args: &Args, flag: &str) -> Result<Option<bool>> {
    match args.get(flag) { None => Ok(None), Some("true") => Ok(Some(true)), Some("false") => Ok(Some(false)), Some(other) => usage(format!("--{flag} is true or false, not {other}.")) }
}

fn field(name: &'static str, value: impl Into<String>) -> (&'static str, String) { (name, value.into()) }

/// With --dry-run: what the command would do, after everything that can be checked without changing anything was
/// (the flags, the sign-in, the control plane). The form it would send is in the data, without any token.
fn dry(args: &Args, would: &str, path: &str, fields: &[(&str, String)]) -> Option<Done> {
    if !args.has("dry-run") { return None }
    let form: serde_json::Map<String, Value> = fields.iter().map(|(k, v)| (k.to_string(), if ["token", "client_secret"].contains(k) { "(given)".into() } else { v.clone().into() })).collect();
    Some(Done { said: vec![format!("Would {would}. Nothing was changed.")], data: json!({ "ok": true, "dry_run": true, "would": would, "form": { "to": path, "fields": form } }) })
}

/// Does what the page's form does, or with --dry-run returns from the command saying what it would do.
macro_rules! apply {
    ($d:expr, $args:expr, $would:expr, $path:expr, $fields:expr) => {{
        let (would, path, fields): (String, &str, &[(&str, String)]) = ($would.into(), $path, $fields);
        if let Some(done) = dry($args, &would, path, fields) { return Ok(done) }
        $d.act(path, fields)?
    }};
}

// (After the macro, which it uses.)
mod people;

/// Runs a command that is not the dashboard itself. `steps` is told each step of a long one as it begins.
pub fn run(args: &Args, steps: &mut dyn FnMut(&str)) -> Result<Done> {
    let w = |i: usize| args.word(i);
    if w(0) == "workspaces" { return workspaces(args) }
    if w(0) == "join" { return people::join(args, steps) }
    enter(args)?;
    name_plane(args);
    match (w(0), w(1)) {
        ("people", _) => people::people(args),
        ("sign_ins", _) => people::sign_ins(args, steps),
        ("status", "") => {
            let mut d = signed_in();
            // (A Cloudflare sign-in whose time is up, renewed or found ended now: not said as signed in on trust.)
            d.check_cloudflare();
            let (signed_in, view) = match given_key() {
                Some(_) => ("with a read key (SUPERCI_KEY)".to_string(), Some(look(&mut d)?.0)),
                None => { let v = d.current()?; if let Some(v) = &v { named_is(v.plane.plane_id(), v.plane.url(), &v.plane.place())? } (d.signed_in_as().unwrap_or_else(|| "nowhere now (AWS's sign-in has ended; this is read with this machine's key)".into()), v) }
            };
            let mut v = match view { Some(v) => json!({ "signed_in": signed_in, "control_plane": plane_json(&v), "status": v.status }), None => json!({ "signed_in": signed_in, "control_plane": null }) };
            // (A sign-in its cloud ended, with what signs in again.)
            v["ended"] = json!(d.ended_notes());
            // Which workspace this is, said to a person only when there are several.
            if let Some(name) = IN.with(|w| w.borrow().clone()) {
                v["workspace"] = name.into();
                v["workspaces"] = store::root().map(|r| store::workspaces_in(&r).len()).unwrap_or(0).into();
            }
            Ok(Done { said: status_lines(&v), data: v })
        }
        ("jobs", "list") => jobs(&page_asked(args, superci_core::records::JOB_FIELDS, false)?),
        ("jobs", "retrieve") => {
            let id = w(2);
            // Or by its run and its name (`--run=ID --job=NAME`; the name may be left out when the run has one job), for
            // a script that started the run.
            let by_run = args.get("run").filter(|_| id.is_empty());
            if by_run.is_none() && (id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit())) { return usage("Say which: `superci jobs retrieve ID`, or `--run=ID --job=NAME` (ids are in `superci jobs list`).") }
            let mut d = signed_in();
            let (v, key) = look(&mut d)?;
            let j = match by_run {
                Some(run) => {
                    let mut of_run: Vec<Value> = v.jobs().into_iter().filter(|j| j["run_id"].as_u64().is_some_and(|n| n.to_string() == run)).collect();
                    // (Run again, a job is there once for each time, by one name: its last is meant.)
                    of_run.sort_by_key(|j| std::cmp::Reverse(j["attempt"].as_u64()));
                    let mut seen = std::collections::HashSet::new();
                    of_run.retain(|j| seen.insert(j["name"].to_string()));
                    let names = || of_run.iter().filter_map(|j| j["name"].as_str()).collect::<Vec<_>>().join(", ");
                    match args.get("job") {
                        Some(name) => of_run.iter().find(|j| j["name"] == name).cloned().ok_or_else(|| if of_run.is_empty() { format!("No jobs of run {run} among the latest this control plane keeps (ids are in `superci runs list`).") } else { format!("Run {run} has no job {name} (its jobs: {}).", names()) })?,
                        None if of_run.len() == 1 => of_run[0].clone(),
                        None if of_run.is_empty() => return Err(format!("No jobs of run {run} among the latest this control plane keeps (ids are in `superci runs list`).").into()),
                        None => return usage(format!("Run {run} has several jobs: say which with --job=NAME ({}).", names())),
                    }
                }
                // (Not among the latest, which came with what the control plane says of itself: asked for by its id.
                // A job is kept ninety days.)
                None => match v.jobs().into_iter().find(|j| j["job_id"].as_u64().is_some_and(|n| n.to_string() == id)) {
                    Some(j) => j,
                    None => by_id(crate::cloudflare::plane_get(v.plane.url(), &key, &format!("/job?id={id}")))?["job"].as_object().cloned().map(Value::Object)
                        .ok_or("That job is not among those this control plane keeps (ids are in `superci jobs list`, older ones with --filter='created:YYYY-MM-DD'; an older control plane gives only the latest: `superci planes update`).")?,
                },
            };
            let words = job_words(&j);
            // Its whole log into a file, whatever its size.
            if let Some(out) = args.get("out") {
                let log = crate::dashboard::whole_log(v.plane.url(), &key, &j)?;
                std::fs::write(out, &log).map_err(|e| format!("{out}: {e}"))?;
                let so_far = ["launching", "launched", "running", "waiting"].contains(&j["state"].as_str().unwrap_or_default());
                return Ok(Done { said: vec![format!("{} ({}, {} lines) is in {out}.", if so_far { "Its log so far (the job is still running)" } else { "Its whole log" }, crate::dashboard::size_words(log.len() as u64), log.iter().filter(|b| **b == b'\n').count())], data: json!({ "job": words, "out": out, "bytes": log.len() }) })
            }
            // Its tests, from its whole log (see `test_results`), instead of the end of its log.
            if args.has("tests") {
                let tests = job_tests(&v, &key, &j);
                let mut said = vec![job_line(&words), words["link"].as_str().unwrap_or_default().to_string()];
                said.extend(tests_lines(&tests, "  "));
                return Ok(Done { said, data: json!({ "job": words, "tests": tests }) })
            }
            // (By its run: the job found's own id.)
            let job_id = j["job_id"].as_u64().map(|n| n.to_string()).unwrap_or_else(|| id.to_string());
            let mut path = format!("/job/log?id={job_id}&bytes={}", args.get("bytes").unwrap_or("200000"));
            path += &crate::dashboard::log_which(&j);
            let got = crate::cloudflare::plane_get(v.plane.url(), &key, &path)
                .map_err(|e| if e.contains("404") { "Reading a job's log needs control plane 0.11.0 or newer: `superci planes update`.".to_string() } else { e })?;
            let mut said = vec![job_line(&words), words["link"].as_str().unwrap_or_default().to_string()];
            // How its start went: what AWS was asked, and what its machine said of its own part.
            if let Some(choice) = words["choice"].as_str() { said.push(format!("{choice}.")) }
            if let Some(images) = words["images"].as_str() { said.push(format!("Docker images: {images}.")) }
            said.extend(job_start_lines(&j));
            if let Some(i) = image_said(&got) { said.push(i) }
            // Where its time went (see the control plane's `history`).
            said.extend(crate::log_view::facts(&got).into_iter().map(|f| format!("It {f}.")));
            // What it would take on each row of its queue (shown only: where it runs follows the order).
            let elsewhere = crate::log_view::estimates(&got);
            if !elsewhere.is_empty() {
                said.push("On each row of its queue (an estimate: the order decides where it runs):".into());
                said.extend(elsewhere.iter().map(|e| format!("  {}: {}", e["name"].as_str().unwrap_or_default(), e["text"].as_str().unwrap_or_default())));
            }
            match got["log"].as_str() {
                Some(log) => {
                    said.push(if got["truncated"] == true { format!("The end of its log ({} bytes in all):", got["bytes"]) } else { "Its log:".to_string() });
                    said.push(log.trim_end().to_string());
                    said.extend(crate::log_view::hint(&j, log));
                    said.extend(log_said(&got, time::SystemTime::now().duration_since(time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)));
                }
                None => said.push(format!("No log: {}.", got["error"].as_str().unwrap_or("the control plane gave none").trim_end_matches('.'))),
            }
            Ok(Done { said, data: json!({ "job": words, "log": got["log"], "truncated": got["truncated"], "log_error": got["error"], "record": got["record"], "moved": got["moved"], "estimates": got["estimates"], "skipped": got["skipped"], "image": got["image"] }) })
        }
        ("runs", "create") => {
            let Some(workflow) = args.get("workflow") else { return usage("Say which workflow: `superci runs create --workflow=.github/workflows/ci.yml` (and --job=NAME when it has several jobs).") };
            let pairs = |flag: &str| args.all(flag).iter().map(|kv| kv.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())).ok_or(format!("--{flag} is NAME=VALUE"))).collect::<std::result::Result<Vec<_>, String>>();
            let (secrets, vars) = match (pairs("secret"), pairs("var")) { (Ok(s), Ok(v)) => (s, v), (Err(e), _) | (_, Err(e)) => return usage(e) };
            // With a run key (SUPERCI_PLANE, SUPERCI_KEY), no sign-in is needed; else this computer's key
            // with the control plane it is kept for (each control plane is handed a key of its own, made from it). A
            // cloud sign-in is needed only to find a control plane, or to hand it the key again: a run needs neither,
            // so it goes on when AWS has ended its sign-in or another account is signed in.
            let (url, key) = match given_key() {
                Some((url, key)) => (url, key),
                None => { let mut d = signed_in(); let (v, key) = look(&mut d)?; (v.plane.url().to_string(), crate::cloudflare::plane_key(&key, v.plane.url())) }
            };
            // A value with what a shell reads as commands (`|`, `;`, `&`, a backquote, `$(`): said, as a workflow that puts
            // it in a `run:` line (or inside its own quotes) runs them. (A secret by its name only.)
            let shelly = |v: &str| ["|", ";", "&", "`", "$(", "\n"].iter().any(|c| v.contains(c));
            for (k, v) in vars.iter().filter(|(_, v)| shelly(v)) { steps(&format!("{}Note: --var {k}'s value has characters a shell runs ({}): a step that puts it in a `run:` line runs them; pass it through `env:` and quote it there.", JOB_LINE, ["|", ";", "&", "`", "$("].iter().filter(|c| v.contains(*c)).copied().collect::<Vec<_>>().join(" "))) }
            for (k, _) in secrets.iter().filter(|(_, v)| shelly(v)) { steps(&format!("{}Note: --secret {k}'s value has characters a shell runs: a step that puts it in a `run:` line runs them; pass it through `env:` and quote it there.", JOB_LINE)) }
            let how = crate::local_run::Follow { quiet: args.has("quiet"), detach: args.has("detach"), dry_run: args.has("dry-run") };
            let inputs = match pairs("input") { Ok(i) => i, Err(e) => return usage(e) };
            // (The GitHub repository it is of, for a checkout whose origin does not say: its cache, its secrets' scope.)
            let repo = args.get("repo").map(str::to_string);
            if let Some(r) = &repo { if !r.split_once('/').is_some_and(|(o, n)| !o.is_empty() && !n.is_empty() && !n.contains('/') && r.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b))) { return usage("--repo is a GitHub repository, OWNER/NAME.") } }
            let runners = args.get("runners").unwrap_or_default().to_string();
            if !["", "api"].contains(&runners.as_str()) { return usage("--runners=api runs its jobs on SuperCI's own runners only (none carried to Blacksmith's or another provider's).") }
            let event = crate::local_run::Event { name: args.get("event").unwrap_or("push").to_string(), labels: args.all("label").iter().map(|l| l.to_string()).collect(), inputs, payload: args.get("event-payload").map(str::to_string), repo, runners };
            ended(crate::local_run::create(&url, &key, workflow, args.get("job"), &event, &secrets, &vars, how, steps)?)
        }
        ("runs", "cancel") => {
            let id = w(2);
            if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) { return usage("Say which: `superci runs cancel ID` (ids are in `superci runs list`).") }
            let (url, key) = match given_key() {
                Some((url, key)) => (url, key),
                None => { let mut d = signed_in(); let (v, key) = look(&mut d)?; (v.plane.url().to_string(), crate::cloudflare::plane_key(&key, v.plane.url())) }
            };
            if args.has("dry-run") { return Ok(Done { said: vec![format!("Would cancel run {id}: its jobs not started end (unless their `if` holds after a cancel), and a running one is told to stop. Nothing was changed.")], data: json!({ "dry_run": true, "would": format!("cancel run {id}") }) }) }
            let got = crate::cloudflare::plane_post(&url, &key, &format!("/runs/{id}/cancel"), &json!({})).map_err(|e| if e.contains("404") { format!("No run {id} here (a newer control plane cancels runs: `superci planes update`; ids are in `superci runs list`).") } else { e })?;
            if let Some(e) = got["error"].as_str() { return Err(e.to_string().into()) }
            let said = if got["github"] == true { format!("GitHub cancels run {id}: its running jobs stop, and their machines end with them.") }
                else if got["over"] == true { format!("Run {id} was over already.") }
                else { format!("Cancelled run {id}: its jobs not started end (as on GitHub, one whose `if` holds after a cancel, as `always()`, still runs); a running one is told to stop (its steps have five minutes), then its machine ends. `superci runs wait {id}` follows it.") };
            Ok(Done { said: vec![said], data: got })
        }
        ("runs", "wait") => {
            let (url, key) = match given_key() {
                Some((url, key)) => (url, key),
                None => { let mut d = signed_in(); let (v, key) = look(&mut d)?; (v.plane.url().to_string(), crate::cloudflare::plane_key(&key, v.plane.url())) }
            };
            ended(crate::local_run::wait(&url, &key, &w(2), crate::local_run::Follow { quiet: args.has("quiet"), ..Default::default() }, steps)?)
        }
        ("usage", "retrieve") => {
            let period = args.get("period").unwrap_or("day");
            let Some(&(_, _, _)) = superci_core::plane::USAGE_PERIODS.iter().find(|(p, _, _)| *p == period) else { return usage("--period is day, week or month.") };
            let mut d = signed_in();
            let (v, _) = look(&mut d)?;
            let u = v.status.as_ref().map(|s| s["usage"][period].clone()).filter(|u| u.is_object()).ok_or("The control plane does not count usage yet: update it (`superci planes update`).")?;
            let (n, f) = (|k: &str| u[k].as_u64().unwrap_or(0), |k: &str| u[k].as_f64().unwrap_or(0.0));
            let span = match period { "week" => "7 days", "month" => "30 days", _ => "24 hours" };
            let (spent, theirs) = (f("usd"), f("host_usd"));
            // (Jobs from a Gitea alone: nobody else would have charged for them.)
            let beside = crate::dashboard::charging(&v.jobs()).is_some();
            let mut said = vec![format!("The last {span}: {} jobs, {} ran{}.", n("jobs"), n("ran"), if n("not_ran") > 0 { format!(", {} did not", n("not_ran")) } else { String::new() }),
                if beside { format!("{:.1} machine minutes; {} minutes as GitHub bills them (each job rounded up).", f("machine_minutes"), n("billed_minutes")) } else { format!("{:.1} machine minutes.", f("machine_minutes")) },
                if !beside { format!("Spent ${spent:.2}.") } else { format!("Spent ${spent:.2}; the same jobs on the code host's own runners: ${theirs:.2}{}.", if theirs > spent { format!(" (${:.2} saved, {:.0}% less)", theirs - spent, (1.0 - spent / theirs) * 100.0) } else { String::new() }) }];
            if let Some(m) = u["wait_median_ms"].as_u64() { said.push(format!("Median wait for a machine: {} s.", (m + 500) / 1000)) }
            // (This calendar month's bill, by account: what spent anything.)
            if period == "month" {
                let mut accounts: Vec<String> = v.status.as_ref().and_then(|s| s["spend"].as_object()).map(|m| m.keys().map(|place| v.records().account_of(place).to_string()).collect()).unwrap_or_default();
                accounts.sort(); accounts.dedup();
                said.extend(accounts.iter().filter(|a| v.spend_account(a) > 0.0).map(|a| format!("{a}: {}", bill_line(&v, a))));
            }
            Ok(Done { said, data: json!({ "period": period, "usage": u }) })
        }
        ("artifacts", operation @ ("list" | "retrieve")) => {
            let mut d = signed_in();
            let (v, key) = look(&mut d)?;
            crate::local_run::new_enough(v.version.as_deref())?;
            let key = crate::cloudflare::plane_key(&key, v.plane.url());
            let run = args.get("run").unwrap_or_default();
            if run.is_empty() || !run.bytes().all(|b| b.is_ascii_digit()) { return usage("Say which run: --run=ID (ids are in `superci runs list`).") }
            if operation == "retrieve" && w(2).is_empty() { return usage("Say which artifact: `superci artifacts retrieve NAME --run=ID` (names are in `superci artifacts list --run=ID`).") }
            if operation == "list" { Ok(crate::local_run::artifacts(v.plane.url(), &key, run)?) } else { Ok(crate::local_run::artifact(v.plane.url(), &key, run, &w(2), args.get("out"))?) }
        }
        ("runs", "list") => {
            let page = page_asked(args, superci_core::records::RUN_FIELDS, true)?;
            let mut d = signed_in();
            let (v, key) = look(&mut d)?;
            let (got, more, next, older) = crate::dashboard::list_page(&v, &key, "/runs", &page)?;
            // (A run's attempts come together: each one the filter holds is listed.)
            let filter = superci_core::filter::parse(&page.0, superci_core::records::RUN_FIELDS, now_ms()).unwrap_or_default();
            let jobs: Vec<Value> = got.iter().map(|j| with_hosts(&v, j)).collect();
            let mut runs: Vec<Value> = runs_of(&jobs).into_iter().filter(|r| filter.matches(r)).map(|r| run_words(&r)).collect();
            if older { runs.truncate(page.1) }
            let mut said = runs.iter().map(run_line).collect::<Vec<_>>();
            // (Runs held up by a route job GitHub gave to no runner: in no list, for none of their jobs is known yet.)
            let held = crate::dashboard::routes_waiting(&v.status.clone().unwrap_or_default());
            if said.is_empty() { said.push(if page.0.is_empty() { "No runs yet.".into() } else { "No runs hold to that filter.".into() }) }
            said.extend(page_end("runs", &page, more, &next, older));
            said.extend(held.iter().map(|(said, w)| format!("{said} ({})", w["page"].as_str().or(w["link"].as_str()).unwrap_or_default())));
            let gone = crate::dashboard::labels_gone(&v.status.clone().unwrap_or_default());
            said.extend(gone.iter().map(|(said, _)| said.clone()));
            Ok(Done { said, data: json!({ "runs": runs, "has_more": more, "next": next, "waiting": held.iter().map(|(_, w)| w).collect::<Vec<_>>(), "waiting_for_labels": gone.iter().map(|(_, w)| w).collect::<Vec<_>>() }) })
        }
        ("runs", "retrieve") => {
            let id = w(2);
            if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) { return usage("Say which: `superci runs retrieve ID` (ids are in `superci runs list`).") }
            let mut d = signed_in();
            let (v, key) = look(&mut d)?;
            // (Among the latest, which came with what the control plane says of itself; else asked for by its id: a
            // run's jobs are kept ninety days.)
            let latest: Vec<Value> = v.jobs().into_iter().filter(|j| j["run_id"].as_u64().is_some_and(|n| n.to_string() == id)).collect();
            let jobs: Vec<Value> = if !latest.is_empty() { latest } else {
                by_id(crate::cloudflare::plane_get(v.plane.url(), &key, &format!("/run?id={id}")))?["jobs"].as_array().cloned().unwrap_or_default()
            };
            let jobs: Vec<Value> = jobs.iter().map(|j| with_hosts(&v, j)).collect();
            let of: Vec<Value> = runs_of(&jobs).iter().map(run_words).collect();
            if of.is_empty() { return Err("No such run is kept (ids are in `superci runs list`; an older control plane gives only its latest: `superci planes update`).".into()) }
            let (mut said, mut data) = (vec![], vec![]);
            // (Each run found has its jobs: a run is made of them. Every job here is of the run asked for: one
            // repository's, and one attempt's, from another's that shares its id.)
            of.iter().rev().for_each(|r| {
                let raw: Vec<&Value> = jobs.iter().filter(|j| j["repo"] == r["repo"] && j["attempt"].as_u64().filter(|a| *a != 0) == r["attempt"].as_u64()).collect();
                let mut its: Vec<Value> = raw.iter().map(|j| job_words(j)).collect();
                said.push(run_line(r));
                said.push(r["link"].as_str().unwrap_or_default().to_string());
                raw.iter().zip(its.iter_mut()).for_each(|(j, words)| {
                    said.push(format!("  {}", job_line(words)));
                    // Its tests, from its whole log: a passed job's too (it may have run fewer than asked, or none),
                    // whatever ran it.
                    if args.has("tests") && (failed_job(j) || j["machine_id"].is_string() || j["conclusion"].is_string()) {
                        let tests = job_tests(&v, &key, j);
                        said.extend(tests_lines(&tests, "    "));
                        words["tests"] = tests;
                    }
                });
                let mut r = r.clone();
                r["job_list"] = its.into();
                data.push(r);
            });
            Ok(Done { said, data: json!({ "runs": data }) })
        }
        ("caches", operation @ ("retrieve" | "list" | "update" | "delete")) => {
            let pick = plane_asked;
            if operation == "update" {
                if !args.has("enabled") && !args.has("size-gb") && !args.has("days") && !args.has("images") { return usage("Say what to change: `superci caches update --size-gb=50` (see `superci help caches`).") }
                let mut d = signed_in();
                to_set(&mut d)?;
                in_use(&d)?;
                if let Some(e) = args.get("enabled") {
                    let on = match e { "true" => true, "false" => false, _ => return usage("--enabled is true or false.") };
                    apply!(d, args, if on { "keep jobs' caches in your AWS account".to_string() } else { "leave jobs to GitHub's own cache".to_string() }, "/routing", &[field("action", "cache_on"), field("on", if on { "on" } else { "off" })]);
                }
                if let Some(gb) = args.get("size-gb") { apply!(d, args, format!("let each repository keep {gb} GB in the cache"), "/routing", &[field("action", "cache_size"), field("size_gb", gb)]); }
                if let Some(days) = args.get("days") { apply!(d, args, format!("let a cache entry go unused for {days} days"), "/routing", &[field("action", "cache_days"), field("days", days)]); }
                if let Some(l) = args.get("images") {
                    let on = match l { "true" => true, "false" => false, _ => return usage("--images is true or false.") };
                    apply!(d, args, if on { "keep the Docker images jobs pull, for their next jobs (Ubuntu 26.04 machines)".to_string() } else { "let Docker pull every image as it always has".to_string() }, "/routing", &[field("action", "cache_images"), field("on", if on { "on" } else { "off" })]);
                }
            }
            if operation == "delete" {
                let Some(repo) = args.get("repo") else { return usage("Say whose: `superci caches delete --repo=OWNER/NAME [KEY] --confirm`.") };
                let key = w(2);
                let would = if key.is_empty() { format!("take every cache entry of {repo} out (jobs then save them anew)") } else { format!("take the cache entry {key} of {repo} out") };
                confirmed(args, &would)?;
                let mut fields = vec![field("repo", repo)];
                if !key.is_empty() { fields.push(field("key", key)) }
                if let Some(scope) = args.get("scope") { fields.push(field("scope", scope)) }
                if let Some(done) = dry(args, &would, "/caches/delete", &fields) { return Ok(done) }
                // Asked of the control plane with this computer's key (a key that only reads may not): no cloud
                // sign-in is needed for it.
                let mut d = signed_in();
                if d.signed_in_as().is_none() && given_key().is_some() { return Err(ONLY_READS.into()) }
                let (v, kept) = look(&mut d)?;
                let body: serde_json::Map<String, Value> = fields.iter().map(|(k, v)| (k.to_string(), Value::String(v.clone()))).collect();
                crate::cloudflare::plane_post(v.plane.url(), &crate::cloudflare::plane_key(&kept, v.plane.url()), "/caches/delete", &Value::Object(body))?;
                return Ok(Done::said(if key.is_empty() { format!("{repo}'s cache entries are out.") } else { format!("{key} is out of {repo}'s cache.") }))
            }
            let d = signed_in();
            let (url, key) = pick(&d)?;
            let repo = args.get("repo").filter(|_| operation == "list");
            let got = crate::cloudflare::plane_get(&url, &key, &match repo { Some(r) => format!("/caches?repo={}", url::form_urlencoded::byte_serialize(r.as_bytes()).collect::<String>()), None => "/caches".into() })
                .map_err(|e| if e.contains(" 404") { "This control plane keeps no cache yet: update it (`superci planes update`).".to_string() } else { e })?;
            let now = got["now_ms"].as_u64().unwrap_or(0);
            let ago = |ms: u64| ago(now, ms);
            let size = |b: u64| if b >= 1_000_000_000 { format!("{:.1} GB", b as f64 / 1e9) } else { format!("{} MB", b.div_ceil(1_000_000)) };
            let mut said = vec![];
            if repo.is_none() {
                said.push(if got["on"] == true { format!("The cache is on: each repository keeps {} GB at most, and an entry goes after {} days unused ({} at most since it was saved).", got["size_gb"], got["days"], got["max_age_days"]) } else { "The cache is off: jobs use GitHub's own cache (`superci caches update --enabled=true`).".into() });
                if got["on"] == true {
                    let i = &got["images"];
                    said.push(match (i["on"].as_bool(), i["layers"].as_u64().unwrap_or(0)) {
                        (Some(true), 0) => "Docker images: kept for each job's next run (Ubuntu 26.04 machines); none yet.".to_string(),
                        (Some(true), n) => format!("Docker images: kept for each job's next run (Ubuntu 26.04 machines): {n} layers now, {}.", size(i["bytes"].as_u64().unwrap_or(0))),
                        (Some(false), _) => "Docker images: not kept (`superci caches update --images=true`).".to_string(),
                        (None, _) => String::new(),
                    });
                    said.retain(|l| !l.is_empty());
                }
                let repos = got["repos"].as_array().cloned().unwrap_or_default();
                if repos.is_empty() { said.push("Nothing kept yet.".into()) }
                for r in &repos { said.push(format!("{:<40} {:>5} entries {:>9}   used {}", r["name"].as_str().or(r["id"].as_str()).unwrap_or_default(), r["entries"], size(r["bytes"].as_u64().unwrap_or(0)), ago(r["used_ms"].as_u64().unwrap_or(0)))) }
            } else {
                let entries = got["entries"].as_array().cloned().unwrap_or_default();
                if got["repo"].is_null() { said.push(format!("{} keeps nothing in the cache.", repo.unwrap_or_default())) }
                for e in &entries { said.push(format!("{:<56} {:<28} {:>9}   used {}", e["key"].as_str().unwrap_or_default(), e["scope"].as_str().unwrap_or_default(), size(e["bytes"].as_u64().unwrap_or(0)), ago(e["used_ms"].as_u64().unwrap_or(0)))) }
            }
            Ok(Done { said, data: got })
        }
        ("secrets", "list") => {
            let mut d = signed_in();
            in_use(&d)?;
            let got = d.kept_secrets_said()?;
            let kept = got["secrets"].as_array().cloned().unwrap_or_default();
            let now = got["now_ms"].as_u64().unwrap_or(0);
            let ago = |ms: u64| ago(now, ms);
            let mut said = vec![];
            if kept.is_empty() { said.push("No secrets kept. A run from a computer gets the ones it names: `printf %s \"$NPM_TOKEN\" | superci secrets create NPM_TOKEN`.".to_string()) }
            for s in &kept {
                let used = match s["used"]["at_ms"].as_u64() {
                    Some(at) => format!("used {} by {}", ago(at), s["used"]["by"].as_str().map(|b| if s["used"]["run_key"] == true { format!("the key {}", b.to_lowercase()) } else { b.to_string() }).unwrap_or_else(|| "a computer".into())),
                    None => "not used yet".into(),
                };
                said.push(format!("{:<28} {:<44} set {}, {used}", s["name"].as_str().unwrap_or_default(), s["said"].as_str().unwrap_or_default(), ago(s["updated_ms"].as_u64().unwrap_or(0))));
            }
            let data: Vec<Value> = kept.iter().map(|s| json!({ "name": s["name"], "scope": s["scope"], "updated_ms": s["updated_ms"], "used": s["used"] })).collect();
            Ok(Done { said, data: json!({ "secrets": data }) })
        }
        ("secrets", "create") | ("secrets", "update") | ("secrets", "delete") => {
            let op = w(1);
            if w(2).is_empty() { return usage(format!("Give its name: `superci secrets {op} NPM_TOKEN`.")) }
            let name = superci_core::secrets::valid_name(w(2))?;
            let scope = superci_core::secrets::valid_scope(args.get("repo"), args.get("branch"), args.get("workflow"), args.get("environment"))?;
            if op == "delete" {
                confirmed(args, &format!("take the secret {name} ({}) out", scope.said()))?;
                let mut d = ready_to_set()?;
                in_use(&d)?;
                if let Some(done) = dry(args, &format!("take the secret {name} ({}) out", scope.said()), "secrets", &[]) { return Ok(done) }
                d.forget_secret(&name, &scope)?;
                return Ok(Done { said: vec![format!("{name} ({}) is taken out: runs from a computer no longer get it.", scope.said())], data: json!({ "ok": true, "name": name, "scope": scope }) })
            }
            // The value: never in the command itself (it would stay in the shell's history), but from a variable or stdin.
            let value = match args.get("value-env") {
                Some(var) => std::env::var(var).map_err(|_| format!("{var} is not set."))?,
                // A person at a terminal: asked for it, typed hidden (never in the command, never in the shell's history).
                None if std::io::IsTerminal::is_terminal(&std::io::stdin()) => crate::host::typed_hidden(&format!("{name}'s value (typed hidden; Enter when done): ")).map_err(|e| format!("The value could not be read: {e}"))?,
                None => { let mut v = String::new(); std::io::Read::read_to_string(&mut std::io::stdin(), &mut v).map_err(|e| e.to_string())?; v.strip_suffix('\n').map(|x| x.strip_suffix('\r').unwrap_or(x).to_string()).unwrap_or(v) }
            };
            superci_core::secrets::valid_value(&value)?;
            let mut d = ready_to_set()?;
            in_use(&d)?;
            let would = format!("{} the secret {name} for {}", if op == "create" { "keep" } else { "give a new value to" }, scope.said());
            if let Some(done) = dry(args, &would, "secrets", &[]) { return Ok(done) }
            d.keep_secret(&name, &scope, &value, op == "create")?;
            Ok(Done { said: vec![format!("{name} is kept for {}: a run from a computer that names it (${{{{ secrets.{name} }}}}) gets it. Your control plane keeps it, and never shows it again.", scope.said())], data: json!({ "ok": true, "name": name, "scope": scope }) })
        }
        ("hosts", "approve") => {
            let Some(code) = superci_core::hosts::code_of(w(2)) else { return usage("Give the code the computer shows: `superci hosts approve BCDF-GHJK`.") };
            let mut d = ready_to_set()?;
            in_use(&d)?;
            let runner = args.get("runner").unwrap_or_default().to_string();
            let into = if runner.is_empty() { String::new() } else { format!(" into {runner}") };
            let said = apply!(d, args, format!("let the computer showing {code} run jobs{into}"), "/hosts/approve", &[field("code", code.clone()), field("runner", runner)]);
            Ok(Done { said: vec![said], data: json!({ "ok": true, "code": code }) })
        }
        ("hosts", "list") | ("hosts", "retrieve") => {
            let mut d = signed_in();
            let plane = in_use(&d)?;
            let got = crate::cloudflare::plane_get(plane.url(), &d.status_key_value(), "/hosts")?;
            let size = |h: &Value| format!("{} {} · {} CPU · {} GB", superci_core::spec::os_name(h["os"].as_str().unwrap_or("linux")), h["arch"].as_str().unwrap_or_default(), h["cpus"], h["memory_mb"].as_u64().unwrap_or(0) / 1024);
            let hosts = got["hosts"].as_array().cloned().unwrap_or_default();
            if w(1) == "retrieve" {
                let Some(h) = hosts.iter().find(|h| h["id"] == w(2)) else { return Err(Fail::Failed(format!("No computer {} here: `superci hosts list` lists them.", w(2)))) };
                let mut said = vec![format!("{} ({}) in {}: {}, SuperCI {}.", h["name"].as_str().unwrap_or_default(), w(2), h["runner"].as_str().unwrap_or_default(), size(h), h["version"].as_str().unwrap_or_default())];
                let running: Vec<&str> = h["running"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                said.push(match h["on"].as_bool() {
                    Some(true) if running.is_empty() => format!("On, with room for {} more job{}.", h["room"]["jobs"], ["s", ""][(h["room"]["jobs"] == 1) as usize]),
                    Some(true) => format!("On, running {}; room for {} more.", running.join(", "), h["room"]["jobs"]),
                    _ => crate::dashboard::waiting_on(h).map_or("Off.".to_string(), |w| format!("Off; {w}.")),
                });
                if h["os"] == "macos" && h["on"] == true {
                    said.push(match h["room"]["macos_jobs"].as_u64() { Some(n) => format!("Room for {n} more macOS job{} (two at once at most).", ["s", ""][(n == 1) as usize]), None => "Takes no macOS jobs.".into() });
                }
                if h["on"] == true { said.extend(h["room"]["notes"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).chain(crate::dashboard::making_words(h))) }
                if let Some((free, disk)) = superci_core::hosts::short_of_disk(h).filter(|_| h["on"] == true) {
                    said.push(format!("Too little free disk for a job: {free} GB free, and a job's disk is {disk} GB with {} GB kept free (`superci-host serve --disk-gb`).", superci_core::hosts::DISK_KEPT_GB));
                }
                if let Some(s) = h["stored"].as_object().filter(|o| !o.is_empty()) {
                    let gb = |k: &str| crate::dashboard::kept_words(s.get(k).and_then(Value::as_u64).unwrap_or(0));
                    let images = ["images", "own_images"].iter().filter_map(|k| s.get(*k).and_then(Value::as_u64)).sum();
                    said.push(format!("Keeps images {}, caches {}, Docker Hub's layers {}.", crate::dashboard::kept_words(images), gb("caches"), gb("layers")));
                }
                return Ok(Done { said, data: h.clone() })
            }
            let state = |h: &Value| match (h["on"].as_bool(), h["running"].as_array().map_or(0, Vec::len)) { (Some(true), 0) => "on".to_string(), (Some(true), n) => format!("{n} running"), _ => "off".to_string() };
            let mut said: Vec<String> = hosts.iter().map(|h| format!("{:<14} {:<24} {:<16} {:<28} {}", h["id"].as_str().unwrap_or_default(), h["name"].as_str().unwrap_or_default(), h["runner"].as_str().unwrap_or_default(), size(h), state(h))).collect();
            if said.is_empty() { said.push(format!("No computers yet. On one: `curl -fsSL https://superci.dev/install-host.sh | sh`, then `superci-host serve --plane={}`.", plane.url())) }
            let waiting = got["waiting"].as_array().cloned().unwrap_or_default();
            said.extend(waiting.iter().map(|j| format!("Waiting: {} with the code {} (`superci hosts approve {1}`)", j["name"].as_str().unwrap_or_default(), j["code"].as_str().unwrap_or_default())));
            // Which jobs go past them, and what changes it. (In words only where its settings can be read too.)
            if got["skips"].as_array().is_some_and(|s| !s.is_empty()) { said.extend(view(&mut d).map(|v| crate::dashboard::skips_view::commands(&v, &got)).unwrap_or_default()) }
            let mut data = json!({ "hosts": hosts, "waiting": waiting });
            if got["skips"].is_array() { data["skips"] = got["skips"].clone() }
            Ok(Done { said, data })
        }
        ("hosts", "update") => {
            if w(2).is_empty() || !args.has("clear-caches") { return usage("Say which and what: `superci hosts update ID --clear-caches` (ids are in `superci hosts list`).") }
            let mut d = ready_to_set()?;
            in_use(&d)?;
            apply!(d, args, format!("clear the caches of the computer {}", w(2)), "/hosts/clear", &[field("id", w(2).to_string())]);
            Ok(Done { said: vec![format!("{}'s caches are cleared when it next asks (within seconds when it is on).", w(2))], data: json!({ "ok": true, "host": w(2) }) })
        }
        ("hosts", "delete") => {
            if w(2).is_empty() { return usage("Say which: `superci hosts delete ID --confirm` (ids are in `superci hosts list`).") }
            confirmed(args, &format!("take the computer {} out of the CI", w(2)))?;
            let mut d = ready_to_set()?;
            in_use(&d)?;
            apply!(d, args, format!("take the computer {} out of the CI", w(2)), "/hosts/remove", &[field("id", w(2).to_string())]);
            Ok(Done { said: vec![format!("{} is taken out: its key ends now.", w(2))], data: json!({ "ok": true, "host": w(2) }) })
        }
        ("keys", "list") => {
            let mut d = signed_in();
            let v = answering(d.current()?.ok_or(NO_PLANE)?)?;
            let status = v.status.clone().unwrap_or_default();
            let runs_of = |name: &str| status["read_keys"].as_array().into_iter().flatten().find(|k| k["name"] == name).map(|k| k["runs"].clone()).filter(|r| !r.is_null());
            let keys: Vec<Value> = read_keys(&status).into_iter().map(|(name, until)| { let mut k = json!({ "name": name.to_lowercase(), "until": day_of(until / 1000) }); if let Some(r) = runs_of(&name) { k["runs"] = r } k }).collect();
            // (Those its people made, beside the ones made from a computer that looks after it.)
            let its = by_id(crate::cloudflare::plane_get(v.plane.url(), &d.status_key_value(), "/keys"))?;
            let theirs = its["people"].as_array().cloned().unwrap_or_default();
            let said = if keys.is_empty() && !theirs.is_empty() { vec![] } else if keys.is_empty() { vec!["No read or run keys. Make one for a coding agent or a script: `superci keys create agent` (with --runs, a run key).".to_string()] }
                else { keys.iter().map(|k| match k.get("runs") {
                    Some(_) => format!("{:<24} run key: reads and starts runs from a computer, until {}", k["name"].as_str().unwrap_or_default(), k["until"].as_str().unwrap_or_default()),
                    None => format!("{:<24} read key, until {}", k["name"].as_str().unwrap_or_default(), k["until"].as_str().unwrap_or_default()),
                }).collect() };
            // Each computer's that looks after this CI (its dashboard), when the control plane can say.
            let mine = d.status_key_name();
            let devices: Vec<Value> = its["devices"].as_array().cloned().unwrap_or_default().into_iter()
                .map(|c| json!({ "name": c["name"], "device": c["device"], "this_device": c["name"].as_str() == Some(mine.as_str()), "last_used_ms": c["last_ms"], "until_ms": c["until_ms"] })).collect();
            let mut said = said;
            if !theirs.is_empty() {
                if !said.is_empty() { said.push(String::new()) }
                said.extend(people::keys_said(&theirs, &crate::dashboard::joined::key_id(&d.status_key_value())));
            }
            if !devices.is_empty() {
                said.push(String::new());
                said.push("Device keys: each device that looks after it (`superci keys delete NAME` takes one out):".into());
                said.extend(devices.iter().map(|c| format!("{:<34} {}{}", c["name"].as_str().unwrap_or_default(), c["device"].as_str().filter(|n| !n.is_empty()).unwrap_or("a device"), if c["this_device"] == true { " (this one)" } else { "" })));
            }
            Ok(Done { said, data: json!({ "keys": keys, "devices": devices, "people": theirs }) })
        }
        ("keys", "create") => {
            if w(2).is_empty() { return usage("Give it a name: `superci keys create agent`.") }
            let Ok(days) = args.get("days").unwrap_or("30").parse::<u64>() else { return usage("--days is a number of days (30 unless given).") };
            // A key that may also start runs from a computer (--runs), within the control plane's own limits.
            if args.has("max-cpu") || args.has("daily-usd") { return usage("A key has no limits of its own: its jobs keep to the control plane's (`superci limits update --max-cpu=64 --daily-usd=50`).") }
            let runs = args.has("runs");
            let mut d = ready_to_set()?;
            let plane = in_use(&d)?;
            let what = if runs { "(a run key: it reads and starts runs from a computer)" } else { "(a read key: it only reads)" };
            if let Some(done) = dry(args, &format!("make a key named {} {what}, good for {days} days", w(2)), "keys", &[]) { return Ok(done) }
            let (key, until) = d.create_key(w(2), days, runs)?;
            if runs {
                return Ok(Done { said: vec![format!("A run key, until {}: it reads, and starts runs from a computer, within this control plane's limits (`superci limits retrieve`). It is shown this once:", day_of(until)), String::new(),
                    format!("  SUPERCI_PLANE={} SUPERCI_KEY={key}", plane.url()), String::new(), "With these two set, `superci runs create --workflow=…` works with no sign-in, and nothing else can be changed.".to_string()],
                    data: json!({ "ok": true, "name": w(2).to_lowercase(), "until": day_of(until), "runs": true, "env": { "SUPERCI_PLANE": plane.url(), "SUPERCI_KEY": key } }) })
            }
            Ok(Done { said: vec![format!("A read key, until {}. It is shown this once:", day_of(until)), String::new(), format!("  SUPERCI_PLANE={} SUPERCI_KEY={key}", plane.url()), String::new(),
                "With these two set, whatever looks works with no sign-in (`superci status`, `superci jobs list`, `superci runners list`…), and nothing can be changed.".to_string()],
                data: json!({ "ok": true, "name": w(2).to_lowercase(), "until": day_of(until), "env": { "SUPERCI_PLANE": plane.url(), "SUPERCI_KEY": key } }) })
        }
        ("keys", "delete") => {
            if w(2).is_empty() { return usage("Say which: `superci keys delete NAME` (names are in `superci keys list`).") }
            let mut d = ready_to_set()?;
            let plane = in_use(&d)?;
            if let Some(done) = dry(args, &format!("end the key named {}", w(2)), "keys", &[]) { return Ok(done) }
            // (One of its people's: one's own, or anyone's as an Admin.)
            let theirs = by_id(crate::cloudflare::plane_get(plane.url(), &d.status_key_value(), "/keys"))?["people"].as_array().cloned().unwrap_or_default();
            if let Some(k) = people::key_named(&theirs, w(2))? {
                return d.act("/people/key/end", &[field("id", k["id"].as_str().unwrap_or_default())])
                    .map(|_| Done { said: vec![format!("The key {} no longer works.", k["name"].as_str().unwrap_or_default())], data: json!({ "ok": true, "id": k["id"], "name": k["name"] }) }).map_err(Fail::from)
            }
            // A computer's (its dashboard's), or one that only reads.
            if w(2).starts_with("DEVICE_KEY_") {
                d.drop_device_key(w(2))?;
                return Ok(Done::said(format!("The device key {} is taken out: that device's dashboard no longer reaches this CI until it opens again with its sign-in.", w(2))))
            }
            d.revoke_key(w(2))?;
            Ok(Done::said(format!("The key {} no longer reads.", w(2).to_lowercase())))
        }
        // In a debug build only, to see (and record, with SUPERCI_RECORD) what a real account answers:
        // `superci debug ec2 REGION ACTION Key=Value…`, `superci debug iam ACTION Key=Value…`, or
        // `superci debug json REGION SERVICE TARGET '{…}'`. A SERVICE
        // with a dot in it is the whole host (budgets.amazonaws.com), a TARGET that starts with a slash is a path
        // (/listRegions), and one that ends in @1.0 is asked in that JSON version.
        // (What a stopped deploy made, removed as "Choose another place" removes it: `superci debug abandon REGION PLANE`.)
        #[cfg(debug_assertions)]
        ("debug", "abandon") => {
            let mut d = signed_in();
            let (_, creds) = d.aws_account(args.get("account").unwrap_or_default())?;
            let left = crate::aws_plane::abandon(&creds, w(2), w(3));
            Ok(Done::said(if left.is_empty() { "nothing left".to_string() } else { format!("left: {}", left.join("; ")) }))
        }
        // (The machines' network of the control plane in use in one region, deleted as removing AWS deletes it, and
        // nothing else: `superci debug networks REGION`.)
        #[cfg(debug_assertions)]
        ("debug", "networks") => {
            let mut d = signed_in();
            let plane_id = view(&mut d)?.plane.plane_id().to_string();
            let (_, creds) = d.aws_account(args.get("account").unwrap_or_default())?;
            if !superci_core::spec::aws_region(w(2)) { return usage("Say which region: `superci debug networks REGION`.") }
            crate::aws::delete_networks(&creds, &plane_id, &[w(2)])?;
            Ok(Done::said(format!("deleted in {}", w(2))))
        }
        // (And the AWS account's own budget, each step by itself: `superci debug budget found|set USD EMAIL [stop]|lift|remove`.)
        #[cfg(debug_assertions)]
        ("debug", "budget") => {
            let mut d = signed_in();
            let plane_id = view(&mut d)?.plane.plane_id().to_string();
            let (account, creds) = d.aws_account(args.get("account").unwrap_or_default())?;
            let http = crate::aws::Blocking::new();
            let b = crate::aws_budget::Budgets { http: &http, creds: &creds, account: &account, plane_id: &plane_id, pause: &crate::aws::pause };
            let said = match w(2) {
                "set" => b.set(w(3).parse().map_err(|_| "set USD EMAIL [stop]")?, Some(w(4)).filter(|e| !e.is_empty()), w(5) == "stop").map(|_| "set".to_string()),
                "lift" => b.lift(w(3) == "again").map(|_| "lifted".to_string()),
                "remove" => b.remove().map(|_| "removed".to_string()),
                _ => b.found().map(|f| format!("{f:?}")),
            };
            let said = match said { Ok(s) => s, Err(e) => format!("refused or failed: {e}") };
            Ok(Done { data: json!({ "answer": said }), said: vec![said] })
        }
        // (One machine started as the control plane starts a job's, with this workspace's AWS sign-in, and ended at
        // once: what AWS answers each step, for the test kit (`SUPERCI_RECORD=FILE superci debug launch REGION [spot|
        // on-demand] [TYPE,TYPE]`).)
        #[cfg(debug_assertions)]
        ("debug", "launch") => {
            let mut d = signed_in();
            let plane_id = view(&mut d)?.plane.plane_id().to_string();
            let (_, creds) = d.aws_account(args.get("account").unwrap_or_default())?;
            let http = crate::aws::Blocking::new();
            let now = || time::SystemTime::now().duration_since(time::UNIX_EPOCH).map(|t| t.as_millis() as u64).unwrap_or(0);
            let region = if w(2).is_empty() { "us-east-1" } else { w(2) };
            let spot = w(3) != "on-demand";
            let types: Vec<String> = if w(4).is_empty() { vec!["c8a.large".into(), "c7a.large".into(), "m7a.large".into()] } else { w(4).split(',').map(str::to_string).collect() };
            let config = superci_core::plane::Config::new(plane_id.clone());
            use superci_core::aws;
            use futures::executor::block_on;
            // (`--image=NAME-*`: another image of its owner's; `--user-data=FILE`: a start script of one's own, the machine
            // left to it (it ends itself), for a bench experiment.)
            let image_name = args.get("image").unwrap_or(&config.image_name).to_string();
            let script = match args.get("user-data") { Some(f) => std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?, None => "#!/bin/bash\npoweroff\n".to_string() };
            let keep = args.has("user-data");
            let (image, image_gb, ..) = block_on(aws::image_for(&http, region, &creds, &config.image_owner, &image_name, aws::pinned_build(aws::image_flavor(&image_name)), now()))?;
            let network = block_on(aws::find_network(&http, region, &creds, &plane_id, now()))?;
            let types = block_on(aws::offered_types(&http, region, &creds, &types, now())).unwrap_or(types);
            let tags = vec![("Name".to_string(), "superci-probe".to_string()), ("superci-plane".to_string(), plane_id.clone()), ("superci-job".to_string(), "1".to_string()), ("superci-repo".to_string(), "acme/app".to_string())];
            let launch = aws::Launch { region, network: network.as_ref(), image: &image, types: &types, user_data: &script, disk_gb: args.get("disk").and_then(|d| d.parse().ok()).unwrap_or(0).max(image_gb).max(20), disk_mibs: 125, disk_iops: 3000, tags: &tags, spot, os: "linux",
                clock: None, skip: &[], avoid: &[], timer: None, jitter_ms: 0, fleet: spot, store_disk: args.get("extra-disk").and_then(|v| v.split_once(':')).and_then(|(g, m)| Some((g.parse().ok()?, m.parse().ok()?))) };
            let mut told = aws::Told::default();
            let started = block_on(aws::run_instance(&http, &creds, &launch, now(), &mut told));
            if let Some(name) = told.template_left.take() { let _ = block_on(aws::delete_template(&http, region, &creds, &name, now())); }
            let said = match &started {
                Ok(m) if keep => format!("started {} ({} in {}) from {image}, left to its script", m.id, m.kind, m.zone),
                Ok(m) => { let ended = block_on(aws::terminate_instance(&http, region, &creds, &m.id, now())); format!("started {} ({} in {}), ended: {ended:?}; asked {:?}", m.id, m.kind, m.zone, told.asked) }
                Err(e) => format!("not started: {e}; refused {:?}", told.refused),
            };
            Ok(Done { data: json!({ "answer": said }), said: vec![said] })
        }
        // (Links signed with this workspace's AWS sign-in, an hour long, for paths in a bucket: `superci debug presign
        // METHOD REGION BUCKET PREFIX PIECES` writes {path: link} for index.json, meta.tar.zst, layers.sqsh and p/000000…
        // to stdout, for trying things on a machine that has no sign-in.)
        #[cfg(debug_assertions)]
        ("debug", "presign") => {
            let mut d = signed_in();
            let (_, creds) = d.aws_account(args.get("account").unwrap_or_default())?;
            let now = time::SystemTime::now().duration_since(time::UNIX_EPOCH).map(|t| t.as_millis() as u64).unwrap_or(0);
            let (method, region, bucket, prefix) = (w(2), w(3), w(4), w(5).trim_matches('/'));
            let pieces: u32 = w(6).parse().map_err(|_| "PIECES is a number")?;
            let mut paths: Vec<String> = ["index.json", "hot.json", "meta.tar.zst", "layers.sqsh", "image-reader", "baseline.txt"].iter().map(|s| s.to_string()).collect();
            paths.extend((0..pieces).map(|i| format!("p/{i:06}")));
            let out = paths.into_iter().map(|p| superci_core::aws::presign(method, &superci_core::aws::s3_url(bucket, region, &format!("{prefix}/{p}")), &creds, region, 3600, now).map(|link| (p, Value::from(link))))
                .collect::<std::result::Result<serde_json::Map<String, Value>, String>>()?;
            println!("{}", serde_json::Value::Object(out));
            Ok(Done { said: vec![], data: json!({}) })
        }
        // (A signed call to an AWS service that speaks REST, S3 among them: `superci debug rest REGION SERVICE METHOD URL
        // [FILE]`, FILE being the body.)
        #[cfg(debug_assertions)]
        ("debug", "rest") => {
            let mut d = signed_in();
            let (_, creds) = d.aws_account(args.get("account").unwrap_or_default())?;
            let body = if w(6).is_empty() { vec![] } else { std::fs::read(w(6)).map_err(|e| format!("{}: {e}", w(6)))? };
            let now = time::SystemTime::now().duration_since(time::UNIX_EPOCH).map(|t| t.as_millis() as u64).unwrap_or(0);
            let mut headers = vec![("x-amz-content-sha256".to_string(), superci_core::crypto::sha256_hex(&body))];
            // (`--header=NAME:VALUE`, signed with the rest: `X-Amz-Invocation-Type:Event`, say.)
            for h in args.all("header") { if let Some((k, v)) = h.split_once(':') { headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string())) } }
            let signed = superci_core::aws::sigv4(w(4), w(5), &headers, &body, &creds, w(2), w(3), &superci_core::aws::amz_date(now))?;
            let mut r = superci_core::io::Request::new(w(4), w(5)).with_body(body);
            r.headers = signed;
            let res = futures::executor::block_on(superci_core::io::Http::send(&crate::aws::Blocking::new(), r))?;
            let said = format!("{} {}", res.status, res.body_text());
            Ok(Done { data: json!({ "answer": said }), said: vec![said] })
        }
        // (One call to Cloudflare's API with this workspace's sign-in: `superci debug cloudflare METHOD PATH [FILE]`.)
        #[cfg(debug_assertions)]
        ("debug", "cloudflare") => {
            let mut d = signed_in();
            // (Renewed as every command renews it, and kept: Cloudflare takes a renewal token once.)
            if d.cf.is_none() { return Err("Sign in with Cloudflare first.".into()) }
            let cf = d.cloudflare()?;
            let body = if w(4).is_empty() { None } else { Some(std::fs::read(w(4)).map_err(|e| format!("{}: {e}", w(4)))?) };
            // (Its analytics, `POST /graphql FILE` with {"query", "variables"}: answered in GraphQL's own shape.)
            let got = if w(3) == "/graphql" {
                let asked: Value = serde_json::from_slice(&body.unwrap_or_default()).map_err(|e| format!("{}: {e}", w(4)))?;
                cf.graphql(asked["query"].as_str().unwrap_or_default(), asked["variables"].clone())?
            } else { cf.debug_call(w(2), w(3), body)? };
            Ok(Done { said: vec![got.to_string()], data: got })
        }
        // (GitHub's runner taking one job from SuperCI's own service, run here: `superci debug runner-service FILE JOB
        // ROOT PORT JITFILE [--secret=N=V] [--var=N=V]`, ROOT being where the runner's calls go, e.g. http://localhost:8080/runner/rig.)
        #[cfg(debug_assertions)]
        ("debug", "runner-service") => {
            let pairs = |flag: &str| args.all(flag).iter().filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
            let said = crate::runner_local::serve(w(2), w(3), w(5).parse().unwrap_or(8099), w(4), &pairs("secret"), &pairs("var"), w(6))?;
            Ok(Done { data: json!({ "answer": said }), said: vec![said] })
        }
        #[cfg(debug_assertions)]
        ("debug", kind @ ("ec2" | "json" | "iam")) => {
            let mut d = signed_in();
            let (_, creds) = d.aws_account(args.get("account").unwrap_or_default())?;
            let now = time::SystemTime::now().duration_since(time::UNIX_EPOCH).map(|t| t.as_millis() as u64).unwrap_or(0);
            let http = crate::aws::Blocking::new();
            let answer = if kind == "iam" {
                let params: serde_json::Map<String, Value> = args.words[3.min(args.words.len())..].iter().filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), Value::from(v))).collect();
                futures::executor::block_on(superci_core::aws::iam(&http, &creds, w(2), Value::Object(params), now))
            } else if kind == "ec2" {
                let params: serde_json::Map<String, Value> = args.words[4.min(args.words.len())..].iter().filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), Value::from(v))).collect();
                futures::executor::block_on(superci_core::aws::ec2(&http, w(2), &creds, w(3), Value::Object(params), now))
            } else {
                let body: Value = serde_json::from_str(w(5)).map_err(|e| e.to_string())?;
                let service = w(3).split('.').next().unwrap_or_default().to_string();
                let host = if w(3).contains('.') { w(3).to_string() } else { format!("{}.{}.amazonaws.com", w(3), w(2)) };
                let (target, kind) = match w(4).strip_suffix("@1.0") { Some(t) => (t, "application/x-amz-json-1.0"), None => (w(4), "application/x-amz-json-1.1") };
                let (path, target) = if target.starts_with('/') { (target, None) } else { ("/", Some(target)) };
                futures::executor::block_on(superci_core::aws::json_call(&http, "POST", &format!("https://{host}{path}"), w(2), &service, target, if target.is_some() { kind } else { "application/json" }, Some(&body), &creds, now)).map(|v| v.to_string())
            };
            let said = match answer { Ok(a) => a, Err(e) => format!("refused or failed: {e}") };
            Ok(Done { data: json!({ "answer": said }), said: vec![said] })
        }
        ("accounts", "list") => {
            let d = signed_in();
            let mut accounts: Vec<Value> = d.aws_accounts_signed_in().into_iter().map(|(id, who)| json!({ "cloud": "aws", "id": id, "signed_in_as": who })).collect();
            accounts.extend(d.other_accounts_signed_in().into_iter().map(|(cloud, id)| json!({ "cloud": cloud, "id": id })));
            // (A sign-in that is over is listed no more: said beside the others, with what signs in again.)
            let notes = d.ended_notes();
            let mut said: Vec<String> = if accounts.is_empty() && notes.is_empty() { vec![NOT_SIGNED_IN.to_string()] } else { accounts.iter().map(|a| format!("{:<11} {}{}", a["cloud"].as_str().unwrap_or_default(), a["id"].as_str().unwrap_or_default(), a["signed_in_as"].as_str().map(|w| format!("  {w}")).unwrap_or_default()).trim_end().to_string()).collect() };
            said.extend(notes.iter().cloned());
            let mut data = json!({ "accounts": accounts });
            if !notes.is_empty() { data["notes"] = json!(notes) }
            Ok(Done { said, data })
        }
        // An account's limit for a month, its providers together (AWS: spot and on-demand machines).
        ("accounts", "update") => {
            let account = w(2);
            if account.is_empty() { return usage("Say which: `superci accounts update aws --monthly-usd=200` (or cloudflare, modal, or a further account's word).") }
            if !["monthly-usd", "daily-usd", "aws-budget", "plan"].iter().any(|f| args.has(f)) { return usage("Say what to change: `superci accounts update aws --monthly-usd=200` (see `superci help accounts`).") }
            let free = args.get("monthly-usd") == Some("free");
            let budget = args.get("aws-budget");
            if account != "aws" && (budget.is_some() || args.has("email")) { return usage("--aws-budget and --email are for aws: a budget in the account itself is AWS's.") }
            if budget.is_some_and(|b| !["none", "emails", "stops", "lift"].contains(&b)) { return usage("--aws-budget is none, emails, stops or lift (see `superci help accounts`).") }
            let mut d = signed_in();
            to_set(&mut d)?;
            in_use(&d)?;
            let seen = view(&mut d)?;
            if account != "aws" && !CLOUDS.contains(&account) && Sandboxes::of(account).is_none() && !seen.records().accounts.iter().any(|a| a.name == account) { return usage(format!("{account} is not an account of this CI.")) }
            // (Its plan, for the month's bill: set alone, before any limit.)
            if let Some(plan) = args.get("plan") {
                let name = superci_core::catalog::plan(&provider_word(&seen, account), plan).map_or("no plan said", |p| p.name);
                apply!(d, args, format!("note {account}'s plan: {name}"), "/routing", &[field("action", "account_plan"), field("account", account), field("plan", plan)]);
                if !["monthly-usd", "daily-usd", "aws-budget"].iter().any(|f| args.has(f)) {
                    // (Read again for its plan as kept; what was read before, if it could not be: it was read once already.)
                    let v = view(&mut d).unwrap_or(seen);
                    return Ok(Done { said: vec![bill_line(&v, account)], data: json!({ "ok": true, "cloud": account, "plan": v.routing().account_plan.get(account) }) })
                }
            }
            let seen = if args.has("plan") { view(&mut d).unwrap_or(seen) } else { seen };
            let now = seen.routing();
            let month = if free { String::new() } else { given_dollars(args, "monthly-usd", now.account_usd.get(account).copied())? };
            let day = given_dollars(args, "daily-usd", now.account_daily_usd.get(account).copied())?;
            let mut fields = vec![field("action", "account_usd"), field("account", account), field("usd", month.clone()), field("daily", day.clone())];
            if let Some(b) = budget { fields.push(field("budget", b)) }
            if let Some(m) = args.get("monthly-usd") { fields.push(field("spend", match m { "free" => "free", "none" => "none", _ => "cap" })) }
            if let Some(email) = args.get("email") { fields.push(field("email", email)) }
            let in_aws = match budget { Some("none") => "; no budget in AWS itself", Some("emails") => "; AWS emails at 80% and 100% of it", Some("stops") => "; AWS emails, and stops new machines at 100% of it", Some("lift") => "; AWS's rule taken off the control plane's role", _ => "" };
            let whose = if account == "aws" { "The AWS account".to_string() } else if CLOUDS.contains(&account) || Sandboxes::of(account).is_some() { format!("The {} account", superci_core::plane::cloud_name(account)) } else { account.to_string() };
            let together = if account == "aws" { "spot and on-demand together" } else { "its runners together" };
            let what = if free { format!("keep {} to its free usage, and {} a day ({together})", whose.replacen("The", "the", 1), or_no_limit(&day)) } else { format!("let {} spend on machines {} a month and {} a day ({together}){in_aws}", whose.replacen("The", "the", 1), or_no_limit(&month), or_no_limit(&day)) };
            apply!(d, args, what, "/routing", &fields);
            let v = view(&mut d)?;
            let routing = v.routing();
            let (spent, cap, today, day_cap) = (v.spend_account(account), routing.account_usd.get(account).copied(), v.spend_today_account(account), routing.account_daily_usd.get(account).copied());
            if account != "aws" {
                return Ok(Done { said: vec![month_line(&whose, spent, cap), day_line(today, day_cap), bill_line(&v, account)], data: json!({ "ok": true, "cloud": account, "monthly_usd": cap, "spent_usd": spent, "daily_usd": day_cap, "spent_today_usd": today }) })
            }
            let said_budget = match &routing.aws_budget { None => "No budget in AWS itself.", Some(b) if b.stop => "In AWS itself: emails at 80% and 100% of the month's limit, and no new machines at 100%.", Some(_) => "In AWS itself: emails at 80% and 100% of the month's limit." };
            Ok(Done { said: vec![month_line("The AWS account", spent, cap), day_line(today, day_cap), bill_line(&v, account), said_budget.to_string()],
                data: json!({ "ok": true, "cloud": "aws", "monthly_usd": cap, "spent_usd": spent, "daily_usd": day_cap, "spent_today_usd": today, "aws_budget": routing.aws_budget.as_ref().map(|b| if b.stop { "stops" } else { "emails" }) }) })
        }
        ("accounts", "retrieve") => {
            if w(2) != "aws" { return usage("Say which cloud's: `superci accounts retrieve aws` (the look is at AWS accounts; other clouds have nothing to look for yet).") }
            let mut d = signed_in();
            let (account, who, look, creds) = d.look_at_aws(args.get("account").unwrap_or_default())?;
            let mut said = aws_look_lines(&account, &who, &look);
            // (And what SuperCI lets it spend, when its control plane is the one in use here. One that does not answer is said:
            // there may well be limits.)
            let here = d.current().ok().flatten();
            let silent = here.as_ref().filter(|v| v.status.is_none()).map(|v| format!("the control plane at {} did not answer", v.plane.url()));
            if let Some(why) = &silent { said.extend([String::new(), format!("What SuperCI lets it spend is not known now: {why}.")]) }
            let plane = here.filter(|v| v.status.as_ref().is_some_and(|s| s["aws"]["account_id"].as_str() == Some(account.as_str())));
            let mut limits = plane.as_ref().map(|v| { let (lines, data) = other_limits(v); said.push(String::new()); said.extend(lines.into_iter().filter(|l| !l.contains("superci runners update"))); data["aws_account"].clone() });
            // Its budget in AWS counts AWS's own bill, hours behind SuperCI's estimate: its emails follow that count.
            if let (Some(v), Some(l)) = (plane.as_ref(), limits.as_mut().filter(|l| !l["aws_budget"].is_null())) {
                if let Ok(Some(found)) = crate::aws_budget::with(&creds, &account, v.plane.plane_id(), |b| b.found()) {
                    said.push(format!("  AWS has counted ${:.2} of its {} so far: its own bill, hours behind SuperCI's estimate. Its emails go at 80% and 100% of that count.", found.spent, superci_core::plane::dollars(found.amount)));
                    l["aws_counted_usd"] = json!(found.spent);
                }
            }
            Ok(Done { said, data: json!({ "cloud": "aws", "id": account, "signed_in_as": who, "kind": look.kind(), "allowed_regions": look.allowed_regions(), "organization": look.organization().map(|r| json!({ "management_account": r.management_account(), "policy": r.policy_id() })), "allows": look, "limits": silent.map_or(json!(limits), |why| json!({ "error": why })) }) })
        }
        ("images", "retrieve") => {
            let name = w(2);
            if name.is_empty() { return usage("Say which: `superci images retrieve NAME` (names are in `superci images list`; one of SuperCI's own, as xcode-27.3, prints its Dockerfile).") }
            let d = signed_in();
            let got = images_said(&d);
            // (One of SuperCI's own is known without a control plane.)
            if let Ok(superci_core::job_image::Named::Ready(r)) = superci_core::job_image::named(name) {
                let text = crate::images::file(name, got.as_ref().map_or(&[], |g| &g.2));
                let kept = got.as_ref().ok().and_then(|(all, now, _)| crate::images::found(all, name).ok().map(|i| crate::images::whole(i, *now))).unwrap_or_default();
                let mut said = match &text { Some(t) => vec![t.trim_end().to_string()], None => vec![format!("{name} is {}: what {} jobs run in, with no file of its own.", if r.version == "slim" { "GitHub's own small image" } else { "GitHub's own runner image" }, if r.os == "windows" { "Windows" } else { "Linux" })] };
                if !kept.is_empty() { said.push(String::new()); said.extend(kept) }
                return Ok(Done { said, data: json!({ "name": name, "ours": true, "file": text }) })
            }
            let (all, now, _) = got?;
            let i = crate::images::found(&all, name)?;
            Ok(Done { said: crate::images::whole(i, now), data: i.clone() })
        }
        ("xcodes", "list") => {
            let d = signed_in();
            let got = images_answer(&d)?;
            Ok(Done { said: crate::images::xcodes(&got), data: json!({ "macs": got["macs"], "wanted": got["wanted"] }) })
        }
        ("xcodes", "retry") => {
            let version = w(2);
            if !superci_core::xcodes::valid(version) { return usage("Say which: `superci xcodes retry 26.3` (`superci xcodes list` says what was stopped).") }
            let mut d = signed_in();
            if d.signed_in_as().is_none() && given_key().is_some() { return Err(ONLY_READS.into()) }
            if let Some(done) = dry(args, &format!("run the jobs again that were stopped for want of Xcode {version}"), "xcodes", &[]) { return Ok(done) }
            let (v, kept) = look(&mut d)?;
            let got = crate::cloudflare::plane_post(v.plane.url(), &crate::cloudflare::plane_key(&kept, v.plane.url()), "/xcodes/again", &json!({ "version": version }))?;
            let (n, refused) = (got["again"].as_u64().unwrap_or(0), got["refused"].as_array().cloned().unwrap_or_default());
            let mut said = vec![match n { 0 if refused.is_empty() => format!("No job was stopped for want of Xcode {version}, or each was run again."), 1 => "1 job runs again.".into(), n => format!("{n} jobs run again.") }];
            said.extend(refused.iter().map(|r| format!("{} not: {}", r["job"].as_str().unwrap_or_default().trim_start_matches("job:"), r["why"].as_str().unwrap_or_default())));
            if refused.is_empty() { Ok(Done { said, data: got }) } else { Err(Fail::Ended(said.join("\n"), got)) }
        }
        ("images", operation @ ("build" | "shell")) => {
            let name = w(2);
            if name.is_empty() { return usage(format!("Say which: `superci images {operation} NAME`, a folder in .github/images (.gitlab/images) here, or one of SuperCI's own.")) }
            let d = signed_in();
            let plane = plane_asked(&d).ok().map(|(url, _)| url);
            crate::images::by_hand(operation, name, plane.as_deref())?;
            Ok(Done { said: vec![], data: json!({ "ok": true, "name": name }) })
        }
        // One made of a repository's folder, by its name: AWS's own image is by its region (below).
        ("images", operation @ ("update" | "delete")) if !w(2).is_empty() && !superci_core::spec::aws_region(w(2)) => {
            let name = w(2);
            if let Ok(superci_core::job_image::Named::Ready(_)) = superci_core::job_image::named(name) {
                return Err(format!("{name} is one of SuperCI's own: a newer one comes with a newer SuperCI (`superci planes update`), and a computer with no room deletes one by itself.").into())
            }
            let would = if operation == "update" { format!("have {name} made again by the next job that names it") } else { format!("delete what is kept of {name}: the next job that names it makes it again") };
            if operation == "delete" { confirmed(args, &would)? }
            let mut d = signed_in();
            if d.signed_in_as().is_none() && given_key().is_some() { return Err(ONLY_READS.into()) }
            let (all, _) = own_images(&d)?;
            let i = crate::images::found(&all, name)?.clone();
            if let Some(done) = dry(args, &would, "images", &[]) { return Ok(done) }
            let (v, kept) = look(&mut d)?;
            let got = crate::cloudflare::plane_post(v.plane.url(), &crate::cloudflare::plane_key(&kept, v.plane.url()), "/images/forget", &json!({ "name": i["name"], "repo": i["repo"] }))?;
            let said = if operation == "update" { format!("The next job that names {name} makes it again.") } else { format!("What was kept of {name} is deleted. A job that names it makes it again.") };
            Ok(Done { said: vec![said], data: crate::images::forgotten(&i, got["versions"].as_u64().unwrap_or(0)) })
        }
        ("images", "list") => {
            let mut d = signed_in();
            // Those of repositories' folders, and what the image AWS's machines start from is in each region.
            let mine = own_images(&d);
            let (all, mut first) = match &mine { Ok((all, now)) => (all.clone(), crate::images::lines(all, *now)), Err(_) => (vec![], vec![]) };
            let looked = match d.look_at_aws(args.get("account").unwrap_or_default()) {
                Err(_) if mine.is_ok() && (!all.is_empty() || d.aws_accounts().is_empty()) => {
                    if first.is_empty() { first.push("No images yet. A job makes its own: a folder in .github/images with a Dockerfile, named by the job's label (`runs-on: superci/image=NAME`).".into()) }
                    return Ok(Done { said: first, data: json!({ "account": null, "images": [], "own": all }) })
                }
                l => l?,
            };
            let (account, _, look, creds) = looked;
            if !first.is_empty() { first.push(String::new()); first.push("What AWS machines start from:".into()) }
            let default = crate::aws::default_kind();
            let mut rows = vec![];
            for (region, there) in &look.images {
                // (A copy that a newer one of its kind replaced goes, now that the newer one is there.)
                let tidied = crate::aws::tidy_copies(&creds, region).unwrap_or_default();
                let mut copies = crate::aws::copied_images(&creds, region).unwrap_or_default();
                copies.sort_by(|a, b| crate::aws::build_of(&b.name).cmp(crate::aws::build_of(&a.name)));
                // The image jobs run on unless they name another, then each other kind the account holds a copy of.
                let mut kinds = vec![default.as_str()];
                for c in &copies { if !kinds.contains(&c.kind()) { kinds.push(c.kind()) } }
                rows.extend(kinds.into_iter().map(|kind| {
                    let (of, other) = (copies.iter().filter(|c| c.kind() == kind).collect::<Vec<_>>(), if kind == default { String::new() } else { format!(" --kind={kind}") });
                    // Its maker builds the image anew every week or two; a copy stays the build it was made of.
                    let behind = if of.is_empty() { None } else { crate::aws::build_to_copy(kind).and_then(|newest| crate::aws::behind(&copies, kind, &newest).map(|have| (have.to_string(), newest))) };
                    let state = match (of.first(), there.filter(|_| kind == default)) {
                        (Some(c), _) if c.state == "available" => format!("your copy {} ({}){}{}", c.id, c.name,
                            match &behind { Some((have, newest)) => format!(": the build of {}; this SuperCI uses the build of {}, `superci images update {region}{other}` copies it in", crate::aws::build_day(have), crate::aws::build_day(newest)), None => String::new() },
                            if tidied.iter().any(|k| k == kind) { format!(" (the copy before it is removed)") } else { String::new() }),
                        (Some(c), _) => format!("your copy {} is being made ({})", c.id, c.state),
                        (None, Some(true)) => "published".to_string(),
                        (None, Some(false)) => format!("none: `superci images create {region}` copies it in"),
                        (None, None) => "not known".to_string(),
                    };
                    json!({ "region": region, "kind": kind, "published": of.is_empty() && kind == default && *there == Some(true), "copies": of, "newer_build": behind.as_ref().map(|(_, newest)| newest),
                        "said": if kind == default { state } else { format!("{kind}: {state}") } })
                }));
            }
            let regions = if rows.is_empty() { vec!["This account can use none of the regions SuperCI works in.".to_string()] } else { rows.iter().map(|r| format!("{:<15} {}", r["region"].as_str().unwrap_or_default(), r["said"].as_str().unwrap_or_default())).collect() };
            Ok(Done { said: first.into_iter().chain(regions).collect(), data: json!({ "account": account, "images": rows, "own": all }) })
        }
        ("images", operation @ ("create" | "update" | "delete")) => {
            let region = w(2);
            if !superci_core::spec::aws_region(region) {
                return usage(match operation {
                    "create" => "Say where: `superci images create REGION` (a region the image jobs run on is not in: `superci images list`).",
                    "update" => "Say which: `superci images update NAME`, an image of your own, or a region your copy of AWS's image is in (`superci images list`).",
                    _ => "Say which: `superci images delete NAME --confirm`, an image of your own, or a region your copy of AWS's image is in (`superci images list`).",
                })
            }
            // The kind of image: the one jobs run on unless they name another (`runs-on: superci`), or one named.
            let default = crate::aws::default_kind();
            let named = match args.get("kind") { Some(k) if !crate::aws::image_kinds().contains(&k) => return usage(format!("--kind is one of {}.", crate::aws::image_kinds().join(", "))), k => k };
            let kind = named.unwrap_or(&default);
            let (image, other) = (if kind == default { "the image jobs run on".to_string() } else { format!("the {kind} image") }, if kind == default { String::new() } else { format!(" --kind={kind}") });
            match operation {
                "create" => {
                    let from = match args.get("from").map(|f| f.split_once(':')) { None => None, Some(Some((r, i))) if superci_core::aws::aws_id(i, "ami-") => Some((r, i)), Some(_) => return usage("--from is a region and an image: --from=eu-west-1:ami-0123456789abcdef0.") };
                    let mut d = signed_in();
                    let (_, creds) = d.aws_account(args.get("account").unwrap_or_default())?;
                    // One copy of a kind is enough: a second would only be paid for.
                    if let Some(copy) = crate::aws::copied_images(&creds, region)?.iter().find(|c| c.kind() == kind && c.live()) { return Err(format!("{region} has your copy of {} already: {} ({}). `superci images delete {region}{other} --confirm` removes it.", if kind == default { "the image" } else { &image }, copy.id, copy.state).into()) }
                    // Where it would come from is read first (the maker's public list): a dry run says it too.
                    let source = crate::aws::copy_source_for(region, kind, from)?;
                    let (from_region, from_image) = (source.1.clone(), source.2.clone());
                    if let Some(done) = dry(args, &format!("copy {image} into {region}, from {from_region} ({from_image})"), "images", &[]) { return Ok(done) }
                    let id = crate::aws::copy_image_into(&creds, region, kind, &source)?;
                    Ok(Done { said: vec![format!("Copying {image} into {region}, from {from_region} ({from_image}): {id}."), "AWS takes about ten minutes; `superci images list` shows when it is there.".to_string(),
                        format!("It is kept in your account's storage there (about $1.50 a month). `superci images delete {region}{other} --confirm` removes it.")], data: json!({ "ok": true, "region": region, "kind": kind, "image": id, "from": { "region": from_region, "image": from_image } }) })
                }
                // A newer build of the image, copied in where the account holds a copy of an older one.
                "update" => {
                    let mut d = signed_in();
                    let (_, creds) = d.aws_account(args.get("account").unwrap_or_default())?;
                    let copies: Vec<superci_core::images::Copy> = crate::aws::copied_images(&creds, region)?.into_iter().filter(|c| c.kind() == kind).collect();
                    if copies.is_empty() { return Err(format!("{region} has no copy of yours{}. `superci images create {region}{other}` copies the image in, where it is not published.", if kind == default { String::new() } else { format!(" of {image}") }).into()) }
                    if let Some(coming) = copies.iter().find(|c| c.state == "pending") { return Err(format!("A copy is on its way into {region} already: {} ({}).", coming.id, coming.name).into()) }
                    let newest = crate::aws::build_to_copy(kind).ok_or("The list of runner images could not be read from GitHub.")?;
                    let Some(have) = crate::aws::behind(&copies, kind, &newest).map(str::to_string) else { return Ok(Done { said: vec![format!("Your copy in {region} is of the build this SuperCI uses ({}).", crate::aws::build_day(&newest))], data: json!({ "ok": true, "region": region, "kind": kind, "newest": true }) }) };
                    let source = crate::aws::copy_source_for(region, kind, None)?;
                    let (from_region, from_image) = (source.1.clone(), source.2.clone());
                    if let Some(done) = dry(args, &format!("copy the build of {} into {region}, from {from_region} ({from_image}), in place of your copy of {}", crate::aws::build_day(&newest), crate::aws::build_day(&have)), "images", &[]) { return Ok(done) }
                    let id = crate::aws::copy_image_into(&creds, region, kind, &source)?;
                    Ok(Done { said: vec![format!("Copying the build of {} into {region}, from {from_region} ({from_image}): {id}.", crate::aws::build_day(&newest)),
                        "AWS takes about ten minutes. Jobs start from your older copy until it is there; then from the new one.".to_string(),
                        "The older copy is removed once the new one is there: at the next `superci images list`, or by the dashboard.".to_string()], data: json!({ "ok": true, "region": region, "kind": kind, "image": id, "from": { "region": from_region, "image": from_image } }) })
                }
                // Every copy the account holds there, or (`--kind`) those of one kind.
                _ => {
                    let would = match named { None => format!("remove your copy of the image jobs run on from {region}: no job can start there after"), Some(_) => format!("remove your copy of {image} from {region}: no job that asks for it can start there after") };
                    confirmed(args, &would)?;
                    let mut d = signed_in();
                    let (_, creds) = d.aws_account(args.get("account").unwrap_or_default())?;
                    if let Some(done) = dry(args, &would, "images", &[]) { return Ok(done) }
                    let (removed, left) = crate::aws::delete_copied_images(&creds, region, named)?;
                    // (One AWS still makes stays: removed now, its storage would be left behind, and paid for.)
                    let mut said = vec![];
                    if removed > 0 { said.push(format!("Removed your copy of the image from {region}, with its storage.")) }
                    if left > 0 { said.push(format!("A copy AWS is still making there stays until it is made: `superci images delete {region}{other} --confirm` again in about ten minutes removes it.")) }
                    if said.is_empty() { said.push(format!("There was no copy of yours in {region}.")) }
                    Ok(Done { data: json!({ "ok": true, "said": said.join(" "), "removed": removed, "being_made": left }), said })
                }
            }
        }
        ("runners", "list") => {
            let mut d = signed_in();
            if args.get("queue").is_none() { return runners_of(&mut d) }
            let v = view(&mut d)?;
            match queue_named(&v, args) { Ok(Some(q)) => Ok(queue_runners(&v, &q)), Ok(None) => Ok(runners_said(&v)), Err(e) => usage(e) }
        }
        ("connections", "list") => connections(),
        ("deliveries", operation @ ("list" | "retrieve")) => {
            let id = w(2);
            if operation == "retrieve" && (id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit())) { return usage("Say which: `superci deliveries retrieve ID` (ids are in `superci deliveries list`).") }
            let mut d = signed_in();
            let (v, key) = look(&mut d)?;
            let got = crate::cloudflare::plane_get(v.plane.url(), &key, &if operation == "retrieve" { format!("/github/deliveries?id={id}") } else { "/github/deliveries".to_string() })
                .map_err(|e| if e.contains("404") { "This needs control plane 0.11.2 or newer: `superci planes update`.".to_string() } else { e })?;
            let s = |x: &Value| x.as_str().unwrap_or_default().to_string();
            let mut said = vec![];
            for app in got.as_array().into_iter().flatten() {
                let list = &app["deliveries"];
                if let Some(e) = list["error"].as_str() { said.push(format!("{}: GitHub would not say ({e})", s(&app["app"]))); continue }
                if operation == "retrieve" {
                    said.push(format!("{} {} {} · answered {} {} · job {} {} {}", s(&list["delivered_at"]), s(&list["event"]), s(&list["action"]), list["status_code"], s(&list["status"]), list["job"], s(&list["job_name"]), list["labels"]));
                    said.push(format!("sent to {}", s(&list["url"])));
                    if let Some(a) = list["answer"].as_str().filter(|a| !a.is_empty()) { said.push(format!("answer: {a}")) }
                } else {
                    for x in list.as_array().into_iter().flatten() {
                        said.push(format!("{}  {:<13} {:<12} {} {}{}  {}", s(&x["delivered_at"]).replace('T', " ").chars().take(19).collect::<String>(), s(&x["event"]), s(&x["action"]), x["status_code"], s(&x["status"]).chars().take(60).collect::<String>(), if x["redelivery"] == true { "  (sent again)" } else { "" }, x["id"]));
                    }
                }
            }
            if said.is_empty() { said.push("GitHub is not connected, or it has sent nothing lately.".into()) }
            Ok(Done { said, data: got })
        }
        ("planes", "list") => planes(),
        ("logout", "") => { let said = signed_in().logout()?; Ok(Done { data: json!({ "ok": true, "done": said }), said }) }
        // One cloud's sign-in (one account's), the others kept.
        ("logout", cloud) => { let said = signed_in().sign_out_of(cloud, args.get("account").unwrap_or_default())?; Ok(Done { data: json!({ "ok": true, "cloud": cloud, "done": said }), said }) }

        ("planes", "create") => {
            let cloud = w(2);
            if !CLOUDS.contains(&cloud) { return usage("Say where: `superci planes create aws --region=us-east-1`, `superci planes create cloudflare` or `superci planes create modal`.") }
            let region = match (cloud, args.get("region")) { ("aws", None) => return usage("Say where: --region=us-east-1 (any AWS region the dashboard's Control plane page lists)."), (_, r) => r.unwrap_or_default().to_string() };
            let mut d = ready()?;
            // (Several accounts or workspaces signed in to: which one is said, never guessed.)
            let accounts: Vec<String> = d.aws_accounts_signed_in().into_iter().map(|(a, _)| a).collect();
            if cloud == "aws" && args.get("account").is_none() && accounts.len() > 1 { return usage(format!("Say which AWS account: --account=ID. Yours: {}.", accounts.join(", "))) }
            let workspaces = d.modal_workspaces();
            if cloud == "modal" && args.get("account").is_none() && workspaces.len() > 1 { return usage(format!("Say which Modal workspace: --account=WORKSPACE. Yours: {}.", workspaces.join(", "))) }
            let (fields, place) = match cloud {
                "aws" => (std::iter::once(field("region", region.clone())).chain(args.get("account").map(|a| field("account", a))).collect(), format!("AWS, in {region}")),
                "cloudflare" => {
                    let accounts = d.cloudflare_accounts();
                    let account = match (args.get("account"), accounts) {
                        (Some(a), _) => a.to_string(),
                        (None, [(only, _)]) => only.clone(),
                        (None, []) => return Err(d.ended_said("Sign in with Cloudflare first.".into()).into()),
                        (None, several) => return usage(format!("Say which account: --account=ID. Yours: {}.", several.iter().map(|(id, name)| format!("{id} ({name})")).collect::<Vec<_>>().join(", "))),
                    };
                    (vec![field("account", account.clone())], format!("Cloudflare, in account {account}"))
                }
                // (In the workspace named, one signed in to; else the one in hand.)
                _ => match (args.get("account"), d.modal_workspace(args.get("account"))) {
                    (Some(a), None) => return Err(d.modal_needed(a).into()),
                    (a, Some(w)) => (a.map(|a| field("account", a)).into_iter().collect(), format!("Modal, in workspace {w}")),
                    (None, None) => (vec![], "Modal".to_string()),
                },
            };
            apply!(d, args, format!("deploy a control plane to {place}"), &format!("/plane/{cloud}"), &fields);
            Ok(Done::said(d.wait(Background::Deploy, steps)?))
        }
        ("planes", "update") => {
            let mut d = ready()?;
            let plane = in_use(&d)?;
            let which = if w(2).is_empty() { format!("in use ({})", plane.place()) } else { w(2).to_string() };
            // (One on this version already is deployed again: what this version has beside it is made where missing.)
            let now = d.current().ok().flatten().and_then(|v| v.version);
            let would = match now.as_deref() {
                // (One a newer SuperCI put there is not put back to this one: refused before anything, a dry run too.)
                Some(v) if crate::view::older(Some(DASHBOARD_VERSION), v) => return Err(newer_plane(v).into()),
                Some(v) if v == DASHBOARD_VERSION => format!("deploy the control plane {which} again: it is on {v} already; what this version has beside it is made where missing"),
                Some(v) => format!("update the control plane {which} from {v} to {DASHBOARD_VERSION}"),
                None => format!("update the control plane {which} to {DASHBOARD_VERSION}"),
            };
            // (Approved with --confirm, where the update changes jobs' machines: see the dashboard's `modal_cores_ask`.)
            let mut fields = vec![field("plane", w(2))];
            if args.has("confirm") { fields.push(field("approve", "modal-cores")) }
            // (A dry run says what the update would wait for: Modal's new sizes approved, where its jobs' machines change.)
            let would = if args.has("dry-run") && !args.has("confirm") && d.modal_cores_unapproved(&plane) {
                format!("{would}, once Modal's new sizes are approved (`superci planes update --confirm`): from {}, a job on Modal gets as many cores as the CPUs it asks for, where it got half", crate::dashboard::MODAL_CORES_SINCE)
            } else { would };
            apply!(d, args, would, "/plane/update", &fields);
            Ok(Done::said(d.wait(Background::Update, steps)?))
        }
        ("planes", "move") => {
            if w(2).is_empty() { return usage("Say where to: `superci planes move ID` (ids are in `superci planes list`).") }
            let mut d = ready()?;
            apply!(d, args, format!("move to the control plane {}: settings, history and runner providers go along, then your code hosts are switched over", w(2)), "/plane/move", &[field("plane", w(2)), field("token", args.get("token").unwrap_or_default())]);
            Ok(Done::said(d.wait(Background::Move, steps)?))
        }
        ("planes", "allow") => {
            let mut d = ready()?;
            let plane = if w(2).is_empty() { in_use(&d)?.plane_id().to_string() } else { w(2).to_string() };
            // (A dry run reads what its role lacks now, and says it.)
            if args.has("dry-run") {
                let lacks = d.role_lacks(&plane)?;
                let said = if lacks.is_empty() { format!("The AWS role of the control plane {plane} has what this version asks for: nothing would change.") }
                    else { format!("Would give the AWS role of the control plane {plane} what it lacks: {}.", lacks.iter().map(|n| format!("{} (since {})", n.what, n.since)).collect::<Vec<_>>().join("; ")) };
                return Ok(Done { said: vec![said.clone()], data: json!({ "dry_run": true, "would": said, "lacks": lacks.iter().map(|n| json!({ "id": n.id, "what": n.what, "since": n.since })).collect::<Vec<_>>() }) })
            }
            apply!(d, args, format!("give the AWS role of the control plane {plane} what this version asks for"), "/permissions/aws", &[field("plane", plane.clone())]);
            Ok(Done::said("Its AWS role has what this version asks for."))
        }
        ("planes", "delete") => {
            if w(2).is_empty() { return usage("Say which: `superci planes delete ID --confirm` (ids are in `superci planes list`).") }
            let would = format!("delete the control plane {} and what was made for it in its cloud", w(2));
            confirmed(args, &would)?;
            let mut d = ready()?;
            Ok(Done::said(apply!(d, args, would, "/plane/delete", &[field("plane", w(2))])))
        }
        ("leave", "") => {
            // `--plane=ID` says which one is stopped (the others go on). What deletes takes its control plane from
            // the command itself, never from SUPERCI_PLANE: without the flag it is the only live one, or it stops.
            let named = args.get("plane").map(str::trim).filter(|p| !p.is_empty()).map(str::to_string);
            if named.is_none() { NAMED.with(|n| n.borrow_mut().take()); crate::view::name(None) }
            let would = match &named {
                Some(id) => format!("stop the control plane {id}: your code hosts stop sending it jobs, and it is deleted with what was made for it"),
                None => "stop SuperCI: your code hosts stop sending jobs, and the control plane is deleted with what was made for it, with the ones that serve nothing".to_string(),
            };
            confirmed(args, &would)?;
            let mut d = ready()?;
            in_use(&d)?;
            let mut fields = vec![field("confirm", "superci")];
            if let Some(id) = &named { fields.push(field("plane", id)) }
            Ok(Done::said(apply!(d, args, would, "/plane/leave", &fields)))
        }

        // A vendor's machines (Blacksmith, GitHub's own, …), reached by their labels: a row in the order, nothing to
        // connect here (its App is installed on GitHub from the vendor's own page).
        // A Gitea's repositories, each sending its jobs here or not.
        ("repositories", "list") => {
            let mut d = signed_in();
            let (view, key) = look(&mut d)?;
            let v = crate::cloudflare::plane_get(view.plane.url(), &key, &format!("/gitea/repos?g={}", gitea_of(&view, args.get("gitea"))?))?;
            let said = v["repos"].as_array().into_iter().flatten().map(|r| format!("{}  {}", if r["enabled"] == true { "on " } else if r["unread"] == true { "?  " } else { "off" }, r["path"].as_str().unwrap_or_default())).collect::<Vec<_>>();
            Ok(Done { said: if said.is_empty() { vec!["No repositories this token's person is an administrator of.".into()] } else { said }, data: v })
        }
        ("repositories", "update") if args.has("enabled") => {
            let enabled = truth(args, "enabled")? == Some(true);
            let repo = w(2);
            if !superci_core::gitea::repo_path(repo) { return usage("Say which: `superci repositories update OWNER/NAME --enabled=true` (they are in `superci repositories list`).") }
            let mut d = ready_to_set()?;
            in_use(&d)?;
            let (which, label) = { let v = view(&mut d)?; (gitea_of(&v, args.get("gitea"))?, v.label()) };
            apply!(d, args, format!("{} {repo}'s jobs here", if enabled { "send" } else { "stop sending" }), "/gitea/repo", &[field("gitea", which), field("repo", repo), field("enabled", if enabled { "true" } else { "false" })]);
            Ok(Done::said(if enabled { format!("Its jobs come here now (runs-on: {label}).") } else { "Its jobs no longer come here.".into() }))
        }
        ("repositories", "update") => {
            let root = crate::local_run::checkout_root("it adds .github/workflows/superci.yml")?;
            let repo = crate::local_run::repository(&root, args.get("repo"));
            if repo.starts_with("local/") { return usage("Say which GitHub repository: --repo=OWNER/NAME (its origin is not GitHub's).") }
            let mut d = signed_in();
            to_set(&mut d)?;
            let would = format!("write .github/workflows/superci.yml in this checkout if missing or an older carrier, and enable the carrier for {repo}");
            let fields = [field("action", "carrier_add"), field("repo", repo.clone())];
            if let Some(done) = dry(args, &would, "/routing", &fields) { return Ok(done) }
            let created = crate::local_run::write_carrier(&root)?;
            d.act("/routing", &fields)?;
            let action = if created { "Wrote" } else { "Kept" };
            Ok(Done { said: vec![format!("{action} .github/workflows/superci.yml. Commit it on {repo}'s default branch and each branch that uses the carrier.")],
                data: json!({ "ok": true, "repo": repo, "path": ".github/workflows/superci.yml", "created": created }) })
        }
        ("workflows", "list" | "update") => {
            let root = crate::local_run::checkout_root("it reads .github/workflows there")?;
            let dir = root.join(".github/workflows");
            let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir).map(|r| r.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "yml" || x == "yaml")).collect()).unwrap_or_default();
            files.sort();
            if files.is_empty() { return usage("No workflows here: .github/workflows has no .yml files.") }
            let name = |p: &std::path::Path| format!(".github/workflows/{}", p.file_name().and_then(|n| n.to_str()).unwrap_or_default());
            let texts: Vec<(std::path::PathBuf, String)> = files.iter().map(|f| std::fs::read_to_string(f).map(|t| (f.clone(), t)).map_err(|e| format!("{}: {e}", name(f)))).collect::<std::result::Result<_, String>>()?;
            let mut d = signed_in();
            let v = view(&mut d)?;
            let base = v.label();
            // (Some providers in the default queue take jobs only through a route job: said where no workflow has one, and
            // the form `update` writes.)
            let kept: Vec<String> = v.order().into_iter().filter(|p| !p.off).map(|p| p.cloud).collect();
            let status = v.status.clone().unwrap_or_default();
            let through = args.has("route-job") || !crate::view::route_services(&status, &kept).is_empty();
            let has_route = |t: &str| t.contains(superci_core::route::USES.split('@').next().unwrap_or_default());
            let route = route_line(&status, &kept, &base).filter(|_| !texts.iter().any(|(_, t)| has_route(t)));
            // (Jobs no provider here can ever run, a Mac's without a Mac: left where they are. A control plane from before it
            // said so: none.)
            let labels: std::collections::BTreeSet<String> = texts.iter().flat_map(|(_, t)| superci_core::route_lines::jobs(t, &base)).filter_map(|j| match j.route { superci_core::route_lines::Route::Routable { label, .. } | superci_core::route_lines::Route::Routed { label, .. } => Some(label), _ => None }).collect();
            let asked: String = labels.iter().take(50).map(|l| format!("&label={}", url::form_urlencoded::byte_serialize(l.as_bytes()).collect::<String>())).collect();
            let checked = if asked.is_empty() { Value::Null } else { plane_asked(&d).ok().and_then(|(url, key)| crate::cloudflare::plane_get(&url, &key, &format!("/labels/check?{}", &asked[1..])).ok()).unwrap_or_default() };
            let never = |l: &str| checked["never"][l].as_str().map(str::to_string);
            if w(1) == "list" {
                use superci_core::route_lines::Route::*;
                let jobs: Vec<(String, superci_core::route_lines::Job)> = texts.iter().flat_map(|(f, t)| superci_core::route_lines::jobs(t, &base).into_iter().map(move |j| (name(f), j))).collect();
                let said = jobs.iter().map(|(f, j)| format!("{f}  {}  {}{}", j.id, match &j.route {
                    Routed { label, fork } => format!("routed ({label}; a fork's pull request on {fork})"),
                    Routable { label, .. } if never(label).is_some() => format!("stays where it is ({})", never(label).unwrap_or_default()),
                    Routable { label, .. } => format!("not routed: `superci workflows update` routes it as {label}"),
                    Other { runs_on } => format!("left as it is: runs-on {runs_on}"),
                }, superci_core::route_lines::vm_note(j).map(|n| format!("; {n}")).unwrap_or_default())).chain(route.clone()).collect();
                let data: Vec<Value> = jobs.iter().map(|(f, j)| json!({ "file": f, "job": j.id, "line": j.line + 1, "route": j.route })).collect();
                return Ok(Done { said, data: json!({ "jobs": data }) })
            }
            let mut stays = vec![];
            let after: Vec<(std::path::PathBuf, String, bool)> = texts.into_iter().map(|(f, t)| {
                let new = if through { superci_core::route_lines::through_route(&t, &base, &never) } else { superci_core::route_lines::update_but(&t, &base, &never) };
                stays.extend(new.left.iter().map(|(job, why)| format!("{}  {job}: left where it is ({why}).", name(&f))));
                let differs = new.text != t;
                (f, new.text, differs)
            }).collect();
            // (A job that starts VMs, on a label not asking for a machine that lets it: said, never changed.)
            let notes: Vec<String> = after.iter().flat_map(|(f, t, _)| superci_core::route_lines::jobs(t, &base).into_iter().filter_map(|j| superci_core::route_lines::vm_note(&j).map(|n| format!("{}  {}: {n}.", name(f), j.id)))).collect();
            let changed: Vec<(std::path::PathBuf, String)> = after.into_iter().filter(|(_, _, differs)| *differs).map(|(f, t, _)| (f, t)).collect();
            let files: Vec<String> = changed.iter().map(|(f, _)| name(f)).collect();
            if let Some(done) = dry(args, &format!("rewrite {} workflow file{} so each job runs through SuperCI", files.len(), if files.len() == 1 { "" } else { "s" }), "", &[]) { return Ok(done) }
            changed.iter().try_for_each(|(f, text)| std::fs::write(f, text).map_err(|e| format!("{}: {e}", name(f))))?;
            let said = if files.is_empty() { vec!["Every job that can be routed is.".to_string()] } else { vec![format!("Rewrote {}{}. Commit and push them: each job then runs where SuperCI places it, and a fork's pull request on GitHub's own runners.", files.join(", "), if through { ", each job placed by a route job" } else { "" })] };
            // (Said by the control plane; one from before it said so says nothing.)
            let nowhere = (checked["connected"] == false).then(|| "No provider is connected yet: connect one before you push these, or the jobs have nowhere to run.".to_string());
            Ok(Done { said: said.into_iter().chain(nowhere).chain(stays.clone()).chain(notes).collect(), data: json!({ "ok": true, "files": files, "route_job": through, "left": stays }) })
        }
        ("runners", "create") if superci_core::vendors::vendor(w(2)).is_some() => {
            let v = superci_core::vendors::vendor(w(2)).unwrap_or(&superci_core::vendors::VENDORS[0]);
            let mut d = signed_in();
            to_set(&mut d)?;
            apply!(d, args, format!("add {} to the order of the control plane in use", v.name), "/routing", &[field("action", "vendor_add"), field("cloud", v.word)]);
            let app = v.app.map(|slug| format!(" Its GitHub App must be installed for your repositories: github.com/apps/{slug}.")).unwrap_or_default();
            Ok(Done { said: vec![format!("{} is in the order now, after the runners there.{app} A job reaches it through the workflow's route job: a job `superci:` with `uses: {}` and `with: {{ jobs: … }}`, a line per job with its label (`build: superci`), and each job's `runs-on: ${{{{ fromJSON(needs.superci.outputs.runs-on).build }}}}`. Runs from a computer reach it through the repository's carrier (`superci repositories update`).", v.name, superci_core::route::USES)], data: json!({ "ok": true, "runner": v.word }) })
        }
        ("runners", "delete") if superci_core::vendors::vendor(w(2)).is_some() => {
            let word = w(2).to_string();
            confirmed(args, &format!("take {word} out of the order"))?;
            let mut d = signed_in();
            to_set(&mut d)?;
            Ok(Done::said(apply!(d, args, format!("take {word} out of the order"), "/routing", &[field("action", "vendor_remove"), field("cloud", word.clone())])))
        }
        // One reached with an API key: given by name, checked by the provider, kept in the control plane alone.
        ("runners", "create") if Sandboxes::of(w(2)).is_some() => {
            let word = w(2).to_string();
            if args.has("queue") { return usage(format!("{word} goes into the default queue: `superci runners create {word}`, then `superci runners order … --queue=NAME`.")) }
            let own = format!("SUPERCI_{}_KEY", Sandboxes::of(&word).map(Sandboxes::account).unwrap_or_default());
            let name = args.get("token-env").unwrap_or(&own);
            let Some(key) = std::env::var(name).ok().filter(|k| !k.trim().is_empty()) else {
                return usage(format!("Give its API key by name: {name}. It goes to your control plane's secrets, and is not kept on this machine. Best made in an account for SuperCI alone: a key reaches everything in its account."))
            };
            let mut d = ready()?;
            let read_by = crate::dashboard::key_read_by(&in_use(&d)?).map(|who| format!(" {who} can read its key.")).unwrap_or_default();
            apply!(d, args, format!("let {word} run jobs for the control plane in use, with the key in {name}"), "/runners/key", &[field("provider", word.clone()), field("token", key), field("address", args.get("url").unwrap_or_default())]);
            Ok(Done::said(format!("{word} runs jobs now.{read_by}")))
        }
        ("runners", "create") => {
            let cloud = w(2);
            if !CLOUDS.contains(&cloud) { return usage(format!("Say which: `superci runners create aws`, `cloudflare`, `modal`, `daytona`, `e2b`, `freestyle`, `blaxel` or `gaara-sandboxes`, or one of: {}.", superci_core::vendors::VENDORS.iter().map(|v| v.word).collect::<Vec<_>>().join(", "))) }
            let mut d = ready()?;
            let plane = in_use(&d)?;
            // (`--queue`: the queue it joins, at its end, and no other; without it, the default queue.)
            let joins = match args.get("queue") {
                None => None,
                Some(q) => {
                    // (Its view, read a moment ago by `ready`, as it stands.)
                    let (queues, default) = view(&mut d).ok().map(|v| queues_of(&v)).unwrap_or_default();
                    match queue_to_join(queues, &default, q) { Ok(x) => x, Err(e) => return usage(e) }
                }
            };
            // As the Add runners page does: a control plane starts machines in its own cloud itself; elsewhere it is
            // connected (AWS: a role it may assume; Cloudflare, Modal: a small launcher there).
            // (Several accounts or workspaces signed in to, and none named for a runner outside the control plane's own
            // cloud: which one is said, never guessed. The CI's own AWS runners, while it has none, go into the account
            // named; after them, an account named is a further one.)
            let accounts: Vec<String> = d.aws_accounts_signed_in().into_iter().map(|(a, _)| a).collect();
            let workspaces = d.modal_workspaces();
            // (Read only where it decides: a control plane that does not say stops the command, nothing guessed.)
            // (One that does not answer said nothing: it is not taken as having no AWS runners.)
            let aws_first = if cloud == "aws" && args.has("account") && !matches!(plane, Plane::Aws { .. }) {
                own_aws_first(view(&mut d).map(|v| (v.online, v.aws)))?
            } else { false };
            match (cloud, &plane, args.get("account")) {
                ("aws", Plane::Aws { .. }, _) | ("modal", Plane::Modal { .. }, _) | (_, _, Some(_)) => {}
                ("aws", _, None) if accounts.len() > 1 => return usage(format!("Say which AWS account: --account=ID. Yours: {}.", accounts.join(", "))),
                ("modal", _, None) if workspaces.len() > 1 => return usage(format!("Say which Modal workspace: --account=WORKSPACE. Yours: {}.", workspaces.join(", "))),
                _ => {}
            }
            let (path, fields) = match (cloud, &plane) {
                ("aws", _) if aws_first => match args.get("region") {
                    Some(r) => ("/aws/connect", vec![field("account", args.get("account").unwrap_or_default()), field("region", r)]),
                    None => return usage("Say where its machines start: `superci runners create aws --account=ID --region=us-east-1`."),
                },
                // (A further account signed in to: by its id, with a region and perhaps its word.)
                ("aws", _) if args.has("account") => match args.get("region") {
                    Some(r) => ("/runners/aws", [Some(field("account", args.get("account").unwrap_or_default())), Some(field("region", r)), args.get("name").map(|n| field("name", n))].into_iter().flatten().collect()),
                    None => return usage("Say where its machines start: `superci runners create aws --account=ID --region=us-east-1`."),
                },
                ("aws", Plane::Aws { .. }) => ("/runners/aws-own", vec![]),
                ("aws", _) => match args.get("region") { Some(r) => ("/aws/connect", vec![field("region", r)]), None => return usage("Say where its machines start: `superci runners create aws --region=us-east-1`.") },
                ("modal", Plane::Modal { workspace, .. }) if args.get("account").is_none_or(|a| a == workspace) => ("/runners/modal-own", vec![]),
                ("modal", _) => ("/runners/modal", [args.get("account").map(|a| field("account", a)), args.get("name").map(|n| field("name", n))].into_iter().flatten().collect()),
                _ => ("/runners/cloudflare", [args.get("account").map(|a| field("account", a)), args.get("name").map(|n| field("name", n))].into_iter().flatten().collect()),
            };
            // (Done, it says nothing of its own.)
            let into = joins.as_ref().map(|q| format!(", in the queue {} alone", q.name)).unwrap_or_default();
            apply!(d, args, format!("let {cloud} run jobs for the control plane in use ({}){into}", plane.place()), path, &fields);
            // (A further one goes by a word of its own.)
            // (A control plane that stops answering here leaves its view without a status: said by the provider.)
            let word = args.get("account").and_then(|a| view(&mut d).ok().and_then(|v| {
                let records = v.records();
                records.accounts.iter().find(|c| c.cloud_id.as_deref() == Some(a)).map(|c| c.name.clone())
                    .or_else(|| v.launchers().into_iter().find(|l| l.url.starts_with(&format!("https://{a}--"))).map(|l| l.cloud))
            })).unwrap_or_else(|| cloud.to_string());
            if let Some(q) = joins {
                let q = joined(q, &word);
                let name = q.name.clone();
                // (Made, it runs in the default queue: a step after it that stops says so, and how to finish.)
                let stopped = |e: String| Fail::Failed(format!("{word} runs jobs now, in the default queue: putting it in the queue {name} alone stopped ({e}). `superci runners order … --queue={name}` and `superci runners order …` finish it."));
                d.act("/queues", &[field("action", "update"), field("name", name.clone()), field("queue", serde_json::to_string(&q).unwrap_or_default()), field("default", "")]).map_err(stopped)?;
                // (Every runner made joins the order, which is the default queue's: taken out of it, as `runners
                // order` takes one out, it is in the one named alone.)
                // (The default queue keeps one runner at least: the only one stays in it too, said so.)
                let (taken, alone) = taken_out(&view(&mut d).map(|v| v.order()).unwrap_or_default(), &word);
                if let Some((on, out)) = taken {
                    let names: Vec<String> = (0..on.len()).map(|i| format!("cloud_{i}")).chain((0..out.len()).map(|i| format!("out_{i}"))).collect();
                    let mut fields: Vec<(&str, String)> = vec![field("action", "order")];
                    fields.extend(names.iter().zip(on.iter().chain(&out)).map(|(name, cloud)| (name.as_str(), cloud.clone())));
                    d.act("/routing", &fields).map_err(stopped)?;
                }
                if alone { return Ok(Done::said(format!("{word} runs jobs now, in the queue {name}, and in the default queue too: it keeps one runner at least, and {word} is the only one."))) }
                return Ok(Done::said(format!("{word} runs jobs now, in the queue {name}.")))
            }
            Ok(Done::said(format!("{word} runs jobs now.")))
        }
        ("runners", "delete") => {
            let cloud = w(2);
            let further = |word: &str| view(&mut signed_in()).map(|v| v.records().runners.iter().any(|r| r.name == word && !r.gone));
            if !CLOUDS.contains(&cloud) && Sandboxes::of(cloud).is_none() && !further(cloud)? { return usage("Say which: `superci runners delete aws --confirm` (or cloudflare, modal, daytona, e2b, freestyle, blaxel, gaara-sandboxes, or a further runner's word).") }
            if Sandboxes::of(cloud).is_some() && args.has("only-here") { return usage(format!("{cloud}'s machines and key go with it: `superci runners delete {cloud} --confirm`.")) }
            let would = format!("remove {cloud} as a runner provider{}", if args.has("only-here") { ", leaving what SuperCI made for it there" } else { " and delete what SuperCI made for it there" });
            confirmed(args, &would)?;
            let mut d = ready()?;
            let plane = in_use(&d)?;
            let mut fields = vec![field("plane", plane.plane_id()), field("cloud", cloud)];
            if args.has("only-here") { fields.push(field("only", "on")) }
            if args.has("stop-jobs") { fields.push(field("stop", "on")) }
            Ok(Done::said(apply!(d, args, would, "/runners/remove", &fields)))
        }
        ("runners", "order") => {
            if args.words.len() < 3 { return usage("Say the order: `superci runners order aws aws-on-demand cloudflare`.") }
            let mut d = signed_in();
            let v = view(&mut d)?;
            let now = v.order();
            to_set(&mut d)?;
            // The places named, in that order; every other one is taken out of the order (its settings kept).
            let order: Vec<String> = args.words[2..].to_vec();
            // (Another queue's runners can be none: `none` empties it; the default queue keeps one at least.)
            let order = if order == ["none"] && args.get("queue").is_some() { vec![] } else { order };
            if let Some(unknown) = order.iter().find(|c| !now.iter().any(|p| p.cloud == **c)) { return usage(format!("{unknown} is not one of your runner providers ({}).", now.iter().map(|p| p.cloud.clone()).collect::<Vec<_>>().join(", "))) }
            // (Another queue's: its runners, those named in that order; the default queue's is the order itself.)
            if let Some(q) = match queue_named(&v, args) { Ok(q) => q, Err(e) => return usage(e) } {
                let name = q.name.clone();
                let q = superci_core::plane::Queue { order: order.clone(), ..q };
                apply!(d, args, if order.is_empty() { format!("take every runner out of the queue {name}") } else { format!("give the queue {name} these runners, in this order: {}", order.join(", ")) }, "/queues", &[field("action", "update"), field("name", name.clone()), field("queue", serde_json::to_string(&q).unwrap_or_default()), field("default", "")]);
                return Ok(queue_runners(&v, &q))
            }
            let out: Vec<String> = now.iter().map(|p| p.cloud.clone()).filter(|c| !order.contains(c)).collect();
            let names: Vec<String> = (0..order.len()).map(|i| format!("cloud_{i}")).chain((0..out.len()).map(|i| format!("out_{i}"))).collect();
            let mut fields: Vec<(&str, String)> = vec![field("action", "order")];
            fields.extend(names.iter().zip(order.iter().chain(&out)).map(|(name, cloud)| (name.as_str(), cloud.clone())));
            apply!(d, args, format!("set the order to {}{}", order.join(", "), if out.is_empty() { String::new() } else { format!(" (taking out {})", out.join(", ")) }), "/routing", &fields);
            let mut said = vec![format!("Order: {}.", order.join(", "))];
            if !out.is_empty() { said.push(format!("Taken out: {}.", out.join(", "))) }
            Ok(Done { said, data: json!({ "ok": true, "order": order, "taken_out": out }) })
        }
        ("runners", "update") => {
            let cloud = w(2);
            // One's own computers that jobs of an architecture, or of a size, may go past: nothing says to change it any more.
            if let Some(arch) = args.get("without") {
                if cloud.is_empty() || !["x64", "arm64", superci_core::archs::SIZE, "none"].contains(&arch) { return usage("Say which of your computers' runners, and which jobs may go past it: `superci runners update computers --without=x64`, or `--without=size` for those larger than one gets there (`none` takes it back).") }
                let (fine, arch) = if arch == "none" { ("no", "") } else { ("yes", arch) };
                let mut d = ready_to_set()?;
                in_use(&d)?;
                let would = if fine == "yes" { format!("let jobs that ask for {} go past {cloud}, with nothing said of it any more", if arch == superci_core::archs::SIZE { "more than they give one" } else { arch }) } else { format!("say again which jobs go past {cloud}") };
                let said = apply!(d, args, would, "/routing", &[field("action", "arch_fine"), field("runner", cloud), field("arch", arch), field("fine", fine)]);
                return Ok(Done { said: vec![said], data: json!({ "ok": true, "runner": cloud, "without": Some(arch).filter(|a| !a.is_empty()) }) })
            }
            // Modal's jobs as Functions (preemptible, a third of a sandbox's price) or as sandboxes.
            let mut d = signed_in();
            let v = view(&mut d)?;
            let order = v.order();
            let Some(pool) = order.iter().find(|p| p.cloud == cloud) else { return usage(format!("Say which: `superci runners update CLOUD …`, one of {}.", order.iter().map(|p| p.cloud.clone()).collect::<Vec<_>>().join(", "))) };
            if args.has("enabled") { return usage(format!("The order says what is used: `superci runners order …` without {cloud} takes it out, with it puts it back.")) }
            if args.has("regions") && superci_core::plane::account_of(cloud) != "aws" && v.records().provider_of(cloud) != "aws" { return usage("--regions is for aws and aws-on-demand.") }
            // The form's fields as they stand, with what was given in their place (the page sends them all).
            let limit = |flag: &str, now: Option<String>| match args.get(flag) { Some("none") => String::new(), Some(v) => v.to_string(), None => now.unwrap_or_default() };
            let regions: Vec<String> = args.get("regions").map(|r| r.split(',').map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).collect()).unwrap_or_default();
            let names: Vec<String> = (0..regions.len()).map(|i| format!("region_{i}")).collect();
            let mut fields: Vec<(&str, String)> = vec![field("action", "pool"), field("cloud", cloud), field("current", order.iter().map(|p| p.cloud.clone()).collect::<Vec<_>>().join(",")),
                field("max", limit("max-jobs", pool.max_jobs.map(|n| n.to_string()))), field("usd", if args.get("monthly-usd") == Some("free") { String::new() } else { limit("monthly-usd", pool.monthly_usd.map(|n| n.to_string())) })];
            // Its spend: an amount, free only, or no limit (unsaid: as it is).
            if let Some(m) = args.get("monthly-usd") { fields.push(field("spend", match m { "free" => "free", "none" => "none", _ => "cap" })) }
            for (name, region) in names.iter().zip(&regions) { fields.push((name, region.clone())) }
            if args.has("networks") { fields.push(field("networks", args.all("networks").into_iter().filter(|n| *n != "none").collect::<Vec<_>>().join("\n"))) }
            if let Some(location) = args.get("location") { fields.push(field("location", location)) }
            if let Some(image) = args.get("image") { fields.push(field("image", if image == "none" { "" } else { image })) }
            let given: Vec<String> = ["max-jobs", "monthly-usd", "regions", "networks", "location", "image"].iter().filter(|f| args.has(f)).map(|f| format!("--{f}={}", args.get(f).unwrap_or_default())).collect();
            if given.is_empty() { return usage(format!("Say what to change: `superci runners update {cloud} --max-jobs=20` (see `superci help runners`).")) }
            to_set(&mut d)?;
            apply!(d, args, format!("update {cloud}: {}", given.join(" ")), "/routing", &fields);
            runners_of(&mut d)
        }
        ("labels", "list") => {
            let labels = view(&mut signed_in())?.labels();
            Ok(Done { said: labels.iter().enumerate().map(|(i, l)| if i == 0 && labels.len() > 1 { format!("{l}  (shown in examples)") } else { l.clone() }).collect(), data: json!({ "labels": labels }) })
        }
        ("labels", operation @ ("create" | "delete")) => {
            if w(2).is_empty() { return usage(format!("Say which: `superci labels {operation} NAME`.")) }
            let would = if operation == "create" { format!("add {} to the labels workflows may name; the ones before keep working", w(2)) } else { format!("stop answering to the label {}: jobs that still name it would wait for a runner that never comes", w(2)) };
            if operation == "delete" { confirmed(args, &would)? }
            let mut d = ready_to_set()?;
            in_use(&d)?;
            // (What the page asks about before it takes one out: said here once it is.)
            let used = view(&mut d)?.status.filter(|_| operation == "delete").and_then(|s| crate::dashboard::label_in_use(&s, w(2)));
            apply!(d, args, would, "/labels", &[field("action", if operation == "create" { "add" } else { "remove" }), field("label", w(2))]);
            let v = view(&mut d)?;
            let labels = v.labels();
            // (Runner services in the default queue: a label reaches them only in a route job.)
            let first = labels.first().cloned().unwrap_or_default();
            let named = if crate::dashboard::default_route_services(&v).is_empty() { format!("`runs-on: {first}`") } else { format!("`{first}` in a route job") };
            let mut said = vec![format!("It answers to: {}.", labels.join(", ")), format!("In a workflow: {named}.")];
            if let Some(used) = &used { said.push(format!("{used} A job that still names {} waits until its workflow names {first}, or `superci labels create {}` adds it back.", w(2), w(2))) }
            Ok(Done { said, data: json!({ "ok": true, "labels": labels, "used": used }) })
        }
        ("labels", "ignore") => {
            if w(2).is_empty() { return usage("Say which: `superci labels ignore NAME`.") }
            let mut d = ready_to_set()?;
            in_use(&d)?;
            apply!(d, args, format!("say nothing more of jobs that wait for the removed label {}", w(2)), "/labels", &[field("action", "ignore"), field("label", w(2))]);
            Ok(Done { said: vec![format!("Jobs that wait for {} are no longer shown. To undo it, add the label and remove it again.", w(2))], data: json!({ "ok": true, "label": w(2) }) })
        }
        ("name", "retrieve") => {
            let name = view(&mut signed_in())?.name();
            Ok(Done { said: vec![name.clone()], data: json!({ "name": name }) })
        }
        ("name", "update") => {
            if w(2).is_empty() { return usage("Say what to call it: `superci name update AcmeCI`.") }
            let mut d = ready_to_set()?;
            in_use(&d)?;
            apply!(d, args, format!("call it {}", w(2)), "/name", &[field("name", w(2))]);
            let name = view(&mut d)?.name();
            Ok(Done { said: vec![format!("It is called {name}.")], data: json!({ "ok": true, "name": name }) })
        }
        ("queues", "list") => {
            let mut d = signed_in();
            let v = view(&mut d)?;
            let (queues, default) = queues_of(&v);
            let status = v.status.clone().unwrap_or_default();
            let said = queues.iter().map(|q| queue_line(q, &default, &status)).collect();
            Ok(Done { said, data: json!({ "queues": queues, "default": default, "kept": v.status.as_ref().is_some_and(|s| s["queues_kept"] == true) }) })
        }
        ("queues", "retrieve") => {
            let name = w(2);
            if name.is_empty() { return usage("Say which: `superci queues retrieve standard` (`superci queues list` lists them).") }
            let mut d = signed_in();
            let v = view(&mut d)?;
            let (queues, default) = queues_of(&v);
            let want = if name == "default" { default.as_str() } else { name };
            let Some(q) = queues.iter().find(|q| q.name == want) else { return usage(format!("{name} is no queue of this CI (its queues: {}).", queues.iter().map(|q| q.name.as_str()).collect::<Vec<_>>().join(", "))) };
            Ok(Done { said: queue_lines(q, &default, &v.status.clone().unwrap_or_default(), &v.label()), data: json!({ "queue": q, "default": q.name == default }) })
        }
        ("queues", operation @ ("create" | "update" | "delete")) => {
            use superci_core::plane::Queue;
            let name = w(2);
            if name.is_empty() { return usage(format!("Say which: `superci queues {operation} release`.")) }
            if operation == "delete" { confirmed(args, &format!("delete the queue {name}: its jobs that wait fail, and so does every job whose label names it from then on"))? }
            if operation == "create" && !superci_core::spec::queue_name(&name) { return usage(format!("{name} cannot name a queue: 2 to 32 lowercase letters, digits and dashes, a dash at neither end, and not default (what a label without queue= goes to).")) }
            // (What there is, read first: then a sign-in to change it.)
            let mut d = signed_in();
            let v = view(&mut d)?;
            to_set(&mut d)?;
            let (queues, default) = queues_kept(&v);
            let found = queues.iter().find(|q| q.name == name).cloned();
            match (operation, &found) {
                ("create", Some(_)) => return usage(format!("{name} is a queue of this CI already: `superci queues update {name} …` changes it.")),
                ("update" | "delete", None) => return usage(format!("{name} is no queue of this CI (its queues: {}).", queues.iter().map(|q| q.name.as_str()).collect::<Vec<_>>().join(", "))),
                _ => {}
            }
            if operation == "delete" {
                if name == default { return usage(format!("{name} is the default queue (where jobs that name none go): make another the default first (`superci queues update OTHER --default`).")) }
                apply!(d, args, format!("delete the queue {name}"), "/queues", &[field("action", "delete"), field("name", name)]);
                return Ok(Done { said: vec![format!("{name} is deleted. Jobs whose label names it fail, saying so.")], data: json!({ "ok": true, "deleted": name }) })
            }
            let was = found.clone().unwrap_or(Queue { name: name.to_string(), ..Default::default() });
            let mut q = queue_given(args, was.clone())?;
            // Renamed: its limits, spend and jobs go on under the new name; labels naming the old one fail, saying it.
            if let Some(to) = args.get("name").filter(|to| *to != name) {
                if operation == "create" { return usage("A new queue is named by its own word: `superci queues create release`.") }
                if !superci_core::spec::queue_name(to) { return usage(format!("{to} cannot name a queue: 2 to 32 lowercase letters, digits and dashes, a dash at neither end, and not default (what a label without queue= goes to).")) }
                if queues.iter().any(|o| o.name == to) { return usage(format!("{to} is another queue of this CI.")) }
                q = superci_core::plane::renamed(&q, to);
            }
            let make_default = args.has("default");
            if operation == "update" && q == was && !make_default { return usage(format!("Say what to change: `superci queues update {name} --max-jobs=4` (see `superci help queues`).")) }
            let renamed = if q.name != name { format!(", renaming it {}: jobs labelled queue={name} fail from then on, saying its new name", q.name) } else { String::new() };
            let would = format!("{} the queue {name}{renamed}{}", if operation == "create" { "make" } else { "change" }, if make_default && name != default { ", and make it the default" } else { "" });
            apply!(d, args, would, "/queues", &[field("action", operation), field("name", name), field("queue", serde_json::to_string(&q).unwrap_or_default()), field("default", if make_default { "on" } else { "" })]);
            // (As written: the dashboard waited until the control plane showed it.)
            let default = if make_default || name == default { q.name.clone() } else { default };
            // (The default queue's runners said as its jobs are placed, see `queues_of`.)
            let q = as_placed(q, name, &default, &queues_kept(&v).1, &queues_of(&v).0);
            Ok(Done { said: queue_lines(&q, &default, &v.status.clone().unwrap_or_default(), &v.label()), data: json!({ "ok": true, "queue": q, "default": q.name == default }) })
        }
        // (The default queue's machine: what `runs-on: superci` alone gets; the dashboard keeps it the default queue's.)
        ("machine", operation @ ("retrieve" | "update")) => {
            let mut d = signed_in();
            let seen = view(&mut d)?;
            // (Another queue's machine: `--queue=NAME`; without it, or naming the default queue, the default one's.)
            let queue = match queue_named(&seen, args) { Ok(q) => q, Err(e) => return usage(e) };
            let now = queue.as_ref().map_or_else(|| seen.machine(), |q| q.machine.clone());
            if operation == "update" {
                use superci_core::spec::{Spec, KEYS};
                // (`queue` says whose machine it is, never a key of the machine.)
                let keys: Vec<&str> = KEYS.iter().copied().filter(|k| *k != "queue").collect();
                if !keys.iter().any(|key| args.has(key)) { return usage("Say what to change: `superci machine update --cpu=4 --ram=16` (see `superci help machine`).") }
                // Each key a label has, by the same name and the same rules: what is given is set (`default` leaves
                // it to each provider's standard again), the rest stays as it is.
                let mut want = now.pairs();
                keys.iter().filter_map(|key| args.get(key).map(|value| (*key, value))).for_each(|(key, value)| {
                    want.retain(|(k, _)| *k != key);
                    if value != "default" { want.push((key, value.to_string())) }
                });
                let mut machine = Spec::default();
                for (key, value) in &want { if let Err(e) = machine.set(key, value) { return usage(e) } }
                if let Err(e) = machine.check() { return usage(e) }
                to_set(&mut d)?;
                let would = if want.is_empty() { "each provider's standard".to_string() } else { machine.label("").trim_start_matches('/').replace('/', ", ") };
                if let Some(q) = queue.clone() {
                    let name = q.name.clone();
                    let q = superci_core::plane::Queue { machine, ..q };
                    apply!(d, args, format!("give the queue {name} this machine: {would}"), "/queues", &[field("action", "update"), field("name", name.clone()), field("queue", serde_json::to_string(&q).unwrap_or_default()), field("default", "")]);
                } else {
                    apply!(d, args, format!("give `runs-on: superci` this machine: {would}"), "/machine", &want);
                }
            }
            let seen = view(&mut d)?;
            if let Some(name) = queue.map(|q| q.name) {
                let (machine, order) = queues_of(&seen).0.into_iter().find(|q| q.name == name).map(|q| (q.machine, q.order)).unwrap_or_default();
                let job_label = format!("{}/queue={name}", seen.label());
                let said = std::iter::once(format!("{} gets: {}.", label_named(&seen.status.clone().unwrap_or_default(), &order, &job_label), machine_words(&serde_json::to_value(&machine).unwrap_or_default()))).chain(route_line(&seen.status.clone().unwrap_or_default(), &order, &job_label)).collect();
                return Ok(Done { said, data: json!({ "ok": true, "queue": name, "machine": machine }) })
            }
            let (machine, label) = (seen.machine(), seen.label());
            let order: Vec<String> = seen.order().into_iter().filter(|p| !p.off).map(|p| p.cloud).collect();
            let said = std::iter::once(format!("{} gets: {}.", label_named(&seen.status.clone().unwrap_or_default(), &order, &label), machine_words(&serde_json::to_value(&machine).unwrap_or_default()))).chain(route_line(&seen.status.clone().unwrap_or_default(), &order, &label)).collect();
            Ok(Done { said, data: json!({ "ok": true, "machine": machine }) })
        }
        ("limits", operation @ ("retrieve" | "update")) => {
            let mut d = signed_in();
            if operation == "update" {
                if !args.has("max-cpu") && !args.has("max-hours") && !args.has("monthly-usd") && !args.has("daily-usd") { return usage("Say what to change: `superci limits update --monthly-usd=200` (see `superci help limits`).") }
                to_set(&mut d)?;
                in_use(&d)?;
                if let Some(max) = args.get("max-cpu") { apply!(d, args, format!("let a label ask for up to {max} CPUs"), "/routing", &[field("action", "max_cpu"), field("max_cpu", max)]); }
                if let Some(hours) = args.get("max-hours") { apply!(d, args, format!("let a job run for up to {hours} hours"), "/routing", &[field("action", "max_hours"), field("max_hours", hours)]); }
                if args.has("monthly-usd") || args.has("daily-usd") {
                    // Both as they stand, with what was given in its place (the page sends them both).
                    let now = view(&mut d)?.routing();
                    let free = args.get("monthly-usd").map_or(now.monthly_usd == Some(0.0), |m| m == "free");
                    let (month, day) = (if free { String::new() } else { given_dollars(args, "monthly-usd", now.monthly_usd)? }, given_dollars(args, "daily-usd", now.daily_usd)?);
                    let said = if free { format!("keep the CI free only (a job goes only where it costs nothing), {} a day", or_no_limit(&day)) } else { format!("let the CI spend on machines {} a month and {} a day", or_no_limit(&month), or_no_limit(&day)) };
                    apply!(d, args, said, "/routing", &[field("action", "monthly_usd"), field("usd", month), field("spend", if free { "free" } else { "" }), field("daily", day)]);
                }
            }
            let v = view(&mut d)?;
            let routing = v.routing();
            let (cpu, hours, spent, today) = (routing.max_cpu.unwrap_or(superci_core::plane::MAX_CPU), routing.max_minutes.unwrap_or(superci_core::plane::MAX_JOB_MINUTES) / 60, v.spend_total(), v.spend_today_total());
            // The CI's own, then every other limit spending counts against (a job is refused at the first one reached).
            let (others, other_data) = other_limits(&v);
            let mut said = vec![format!("{} (`superci limits update --monthly-usd=N --daily-usd=N`)", month_line("The CI", spent, routing.monthly_usd).trim_end_matches('.')), day_line(today, routing.daily_usd)];
            said.extend(others);
            said.extend([format!("A label may ask for up to {cpu} CPUs."), format!("A job may run for up to {hours} hours (6 at most on Cloudflare, 24 on Modal).")]);
            Ok(Done { said, data: json!({ "ok": true, "max_cpu": cpu, "max_hours": hours, "monthly_usd": routing.monthly_usd, "free_only": routing.monthly_usd == Some(0.0), "spent_usd": spent, "daily_usd": routing.daily_usd, "spent_today_usd": today,
                "aws_account": other_data["aws_account"], "providers": other_data["providers"] }) })
        }
        ("public_repos", "list") => {
            let allowed = view(&mut signed_in())?.routing().public_repos;
            Ok(Done { said: if allowed.is_empty() { vec!["No public repository is allowed to run here. Allow one: `superci public_repos create OWNER/REPO`.".into()] } else { allowed.clone() }, data: json!({ "public_repos": allowed }) })
        }
        ("runner_images", "list") => {
            let images = view(&mut signed_in())?.routing().images;
            let said = if images.is_empty() { vec!["No image of your own. Add one: `superci runner_images create NAME --reference=REGISTRY/IMAGE:TAG`.".into()] }
                else { images.iter().map(|(name, i)| format!("{name}  {}{}", i.reference, i.modal_secret.as_ref().map(|s| format!("  (Modal Secret {s})")).unwrap_or_default())).collect() };
            Ok(Done { said, data: json!({ "runner_images": images }) })
        }
        ("runner_images", "create") => {
            let Some(reference) = args.get("reference").filter(|_| !w(2).is_empty()) else { return usage("Say which and where: `superci runner_images create NAME --reference=REGISTRY/IMAGE:TAG`.") };
            let mut d = ready_to_set()?;
            in_use(&d)?;
            apply!(d, args, format!("let jobs on Modal start from {reference} when their label says image={}", w(2)), "/routing",
                &[field("action", "image_add"), field("name", w(2)), field("reference", reference), field("modal_secret", args.get("modal-secret").unwrap_or_default())]);
            Ok(Done::said(format!("Jobs on Modal start from {reference} when their label says image={} (runs-on: superci/image={}).", w(2), w(2))))
        }
        // One write of the routing (see the dashboard's `image_update`): never a delete and a create, between which a
        // job naming it would fail as an unknown image.
        ("runner_images", "update") => {
            let (to, secret_to) = (args.get("reference"), args.get("modal-secret"));
            if w(2).is_empty() || (to.is_none() && secret_to.is_none()) { return usage("Say which and what: `superci runner_images update NAME --reference=REGISTRY/IMAGE:TAG` (or --modal-secret=SECRET, empty for none).") }
            if to.is_some_and(|r| !superci_core::plane::valid_image_reference(r)) { return usage("Check the image's address: as `docker pull` takes it, ghcr.io/acme/ci:2026-10, or by its digest (ghcr.io/acme/ci@sha256:…).") }
            if secret_to.is_some_and(|s| !s.is_empty() && !superci_core::plane::valid_modal_secret(s)) { return usage("Check the Modal Secret's name: letters, digits, dashes, underscores and dots, as Modal names a Secret.") }
            let mut d = ready_to_set()?;
            let Some(had) = view(&mut d)?.routing().images.remove(w(2)) else { return Err(Fail::Failed(crate::dashboard::no_image(w(2)))) };
            let reference = to.unwrap_or(&had.reference).to_string();
            let secret = secret_to.map(str::to_string).or(had.modal_secret).filter(|s| !s.is_empty());
            let with = secret.as_ref().map(|s| format!(" (Modal Secret {s})")).unwrap_or_default();
            let mut fields = vec![field("action", "image_update"), field("name", w(2))];
            if let Some(r) = to { fields.push(field("reference", r)) }
            if let Some(s) = secret_to { fields.push(field("modal_secret", s)) }
            apply!(d, args, format!("let jobs on Modal whose label says image={} start from {reference}{with}, in place of {}", w(2), had.reference), "/routing", &fields[..]);
            Ok(Done::said(format!("Jobs on Modal start from {reference}{with} when their label says image={} (runs-on: superci/image={}).", w(2), w(2))))
        }
        ("runner_images", "delete") => {
            if w(2).is_empty() { return usage("Say which: `superci runner_images delete NAME`.") }
            let mut d = ready_to_set()?;
            in_use(&d)?;
            apply!(d, args, format!("forget the image {}: jobs that name it fail", w(2)), "/routing", &[field("action", "image_remove"), field("name", w(2))]);
            Ok(Done::said(format!("{} is no longer an image here.", w(2))))
        }
        ("public_repos", operation @ ("create" | "delete")) => {
            let action = if operation == "create" { "add" } else { "remove" };
            if w(2).is_empty() { return usage(format!("Say which: `superci public_repos {operation} OWNER/REPO`.")) }
            let mut d = ready_to_set()?;
            in_use(&d)?;
            apply!(d, args, if action == "add" { format!("let the public repository {} run here", w(2)) } else { format!("stop the public repository {} from running here", w(2)) }, "/routing", &[field("action", format!("public_{action}")), field("repo", w(2))]);
            Ok(Done::said(if action == "add" { format!("{} may run here (never a fork's pull request).", w(2)) } else { format!("{} no longer runs here.", w(2)) }))
        }

        ("connections", "delete") if w(2) == "github" => {
            if w(3).is_empty() { return usage("Say which: `superci connections delete github OWNER --confirm`.") }
            let would = format!("uninstall the GitHub App of {}: its jobs then wait for runners that never come", w(3));
            confirmed(args, &would)?;
            let mut d = ready()?;
            let apps = view(&mut d)?.status.as_ref().and_then(|s| s["apps"].as_array().cloned()).unwrap_or_default();
            let at = apps.iter().position(|a| a["owner"].as_str().is_some_and(|o| o.eq_ignore_ascii_case(w(3)))).ok_or_else(|| format!("{} is not connected here.", w(3)))?;
            // (The first one connected is the control plane's own: it goes with the control plane.)
            if at == 0 { return Err(format!("{}'s App is the first this control plane was connected with: it stays while the control plane does (`superci leave` stops SuperCI). Organizations added after it are removed this way.", w(3)).into()) }
            let app = &apps[at];
            Ok(Done::said(apply!(d, args, would, "/github/remove", &[field("app", app["id"].as_u64().unwrap_or_default().to_string())])))
        }
        ("connections", "create") if w(2) == "gitlab" => {
            let name = args.get("token-env").unwrap_or("SUPERCI_GITLAB_TOKEN");
            let Some(token) = std::env::var(name).ok().filter(|t| !t.trim().is_empty()) else {
                return usage(format!("Give the GitLab token by name: {name} (a project, group or personal access token with the scopes api, create_runner and manage_runner). It goes to your control plane, and is not kept on this machine."))
            };
            let url = args.get("url").unwrap_or("https://gitlab.com");
            let mut d = ready()?;
            in_use(&d)?;
            // (Done, it says nothing of its own.)
            apply!(d, args, format!("connect {url} with the token in {name}"), "/gitlab/connect", &[field("url", url), field("token", token), field("which", args.get("gitlab").unwrap_or_default())]);
            Ok(Done::said("GitLab is connected. Its projects send jobs here once switched on: `superci projects list`, then `superci projects update PROJECT_ID --enabled=true`."))
        }
        ("projects", "list") => {
            let mut d = signed_in();
            let (view, key) = look(&mut d)?;
            let v = crate::cloudflare::plane_get(view.plane.url(), &key, &format!("/gitlab/projects?g={}", args.get("gitlab").unwrap_or_default()))?;
            let said = v["projects"].as_array().into_iter().flatten().map(|p| format!("{:>10}  {}  {}", p["id"].as_u64().unwrap_or_default(), if p["enabled"] == true { "on " } else if p["unread"] == true { "?  " } else { "off" }, p["path"].as_str().unwrap_or_default())).collect::<Vec<_>>();
            Ok(Done { said: if said.is_empty() { vec!["No projects this token can reach.".into()] } else { said }, data: v })
        }
        ("projects", "update") => {
            let Some(enabled) = truth(args, "enabled")? else { return usage("Say which way: `superci projects update PROJECT_ID --enabled=true` (or false).") };
            let mut fields = vec![field("gitlab", args.get("gitlab").unwrap_or_default())];
            let would = match (enabled, args.has("all"), w(2)) {
                (true, true, _) => { fields.push(field("all", "on")); "send every project's jobs here".to_string() }
                (false, true, _) => return usage("Projects are switched off one at a time: `superci projects update PROJECT_ID --enabled=false`."),
                (_, _, "") => return usage("Say which: `superci projects update PROJECT_ID --enabled=true` (ids are in `superci projects list`)."),
                (_, _, id) => { fields.push(field("id", id)); fields.push(field("enabled", if enabled { "true" } else { "false" })); format!("{} project {id}'s jobs here", if enabled { "send" } else { "stop sending" }) }
            };
            let mut d = ready_to_set()?;
            in_use(&d)?;
            apply!(d, args, would, "/gitlab/project", &fields);
            Ok(Done::said(if enabled { "Its jobs come here now (tags: superci)." } else { "Its jobs no longer come here." }))
        }
        ("connections", "delete") if w(2) == "gitlab" => {
            let would = "disconnect that GitLab: its projects stop sending jobs here and its token is forgotten";
            confirmed(args, would)?;
            let mut d = ready()?;
            in_use(&d)?;
            apply!(d, args, would, "/gitlab/disconnect", &[field("gitlab", w(3))]);
            Ok(Done::said("GitLab is disconnected."))
        }
        ("connections", "create") if w(2) == "gitea" => {
            let name = args.get("token-env").unwrap_or("SUPERCI_GITEA_TOKEN");
            let Some(token) = std::env::var(name).ok().filter(|t| !t.trim().is_empty()) else {
                return usage(format!("Give the Gitea token by name: {name} (an access token with the scopes write:repository and read:user, of an administrator of the repositories). It goes to your control plane, and is not kept on this machine."))
            };
            let Some(url) = args.get("url") else { return usage("Say where it is: `superci connections create gitea --url=https://git.example.com`.") };
            let mut d = ready()?;
            in_use(&d)?;
            apply!(d, args, format!("connect {url} with the token in {name}"), "/gitea/connect", &[field("url", url), field("token", token)]);
            Ok(Done::said("Gitea is connected. Its repositories send jobs here once switched on: `superci repositories list`, then `superci repositories update OWNER/NAME --enabled=true`."))
        }
        ("connections", "delete") if w(2) == "gitea" => {
            let would = "disconnect that Gitea: its repositories stop sending jobs here and its token is forgotten";
            confirmed(args, would)?;
            let mut d = ready()?;
            in_use(&d)?;
            let which = gitea_of(&view(&mut d)?, Some(w(3)).filter(|w| !w.is_empty()))?;
            apply!(d, args, would, "/gitea/disconnect", &[field("gitea", which)]);
            Ok(Done::said("Gitea is disconnected."))
        }
        // (`superci connections create github OWNER` opens the browser: see `in_browser`.)
        ("connections", operation @ ("create" | "delete")) => usage(if operation == "create" { "Say which: `superci connections create github OWNER`, `superci connections create gitlab --url=https://gitlab.com`, or `superci connections create gitea --url=https://git.example.com`." } else { "Say which: `superci connections delete github OWNER --confirm`, `superci connections delete gitlab [ID] --confirm`, or `superci connections delete gitea [ID] --confirm`." }),
        (word, operation) => usage(match HELP.iter().find(|(w, ..)| *w == word) {
            Some(_) if operation.is_empty() => format!("`superci {word}` takes an operation."),
            Some(_) => format!("`{operation}` is not an operation of `superci {word}`."),
            None if word.is_empty() => String::new(),
            None => format!("`{word}` is not a command of superci."),
        }),
    }
}

/// A limit in dollars as a command gives it: an amount above zero, or `none` (empty: no limit). (A month's `free` is no
/// amount: read before.)
fn dollars(given: &str) -> Result<String> {
    if given == "none" { return Ok(String::new()) }
    match given.parse::<f64>() { Ok(n) if n > 0.0 && n.is_finite() => Ok(given.to_string()), _ => Err("A limit is dollars (`--monthly-usd=200`), or `none`; a month's, also `free`.".into()) }
}

/// A limit a flag gives (`none` lifts it), or the one that stands when the flag was not given: as the page's field.
fn given_dollars(args: &Args, flag: &str, now: Option<f64>) -> Result<String> {
    match args.get(flag) { Some(given) => dollars(given), None => Ok(now.map(|n| n.to_string()).unwrap_or_default()) }
}

/// A limit as a sentence has it: `$200`, or `without limit`.
fn or_no_limit(usd: &str) -> String { if usd.is_empty() { "without limit".to_string() } else { format!("up to ${usd}") } }

/// The other limits spending counts against, each with the command that changes it: the AWS account's for a month and
/// a day (its providers together) with its budget in AWS itself, and each provider's own for a month. With what each
/// has spent; as data too.
fn other_limits(v: &crate::view::PlaneView) -> (Vec<String>, Value) {
    let routing = v.routing();
    let mut said = vec![];
    let aws = v.status.as_ref().is_some_and(|s| !s["aws"].is_null()) || routing.account_usd.contains_key("aws");
    let (month, day) = (routing.account_usd.get("aws").copied(), routing.account_daily_usd.get("aws").copied());
    if aws {
        said.push(format!("{} (`superci accounts update aws --monthly-usd=N --daily-usd=N`)", month_line("The AWS account", v.spend_account("aws"), month).trim_end_matches('.')));
        if day.is_some() { said.push(format!("  {}", day_line(v.spend_today_account("aws"), day))) }
        said.push(match &routing.aws_budget {
            None => "No budget in AWS itself, so AWS sends no email at 80% or 100% (`superci accounts update aws --aws-budget=emails --email=ADDRESS` adds one).".to_string(),
            Some(b) if b.stop => "In AWS itself: a budget that emails at 80% and 100% of the account's monthly limit, and stops new machines at 100%.".to_string(),
            Some(_) => "In AWS itself: a budget that emails at 80% and 100% of the account's monthly limit.".to_string(),
        });
    }
    // Every other account with a limit.
    let accounts: Vec<Value> = routing.account_usd.keys().chain(routing.account_daily_usd.keys()).filter(|a| *a != "aws").collect::<std::collections::BTreeSet<_>>().into_iter().map(|a| {
        let (month, day) = (routing.account_usd.get(a).copied(), routing.account_daily_usd.get(a).copied());
        said.push(format!("{} (`superci accounts update {a} --monthly-usd=N --daily-usd=N`)", month_line(&format!("The account {a}"), v.spend_account(a), month).trim_end_matches('.')));
        if day.is_some() { said.push(format!("  {}", day_line(v.spend_today_account(a), day))) }
        json!({ "account": a, "monthly_usd": month, "daily_usd": day, "spent_usd": v.spend_account(a), "spent_today_usd": v.spend_today_account(a) })
    }).collect();
    // Free only: each cloud account and runner kept to its free usage (a runner service's are unless set otherwise).
    for a in &routing.account_free { said.push(format!("The account {a} takes jobs only within its free usage (`superci accounts update {a} --monthly-usd=N` lets it spend).")) }
    let pools: Vec<Value> = routing.order.iter().filter(|p| superci_core::vendors::vendor(&p.cloud).is_none()).filter_map(|p| match (p.free_only(), p.monthly_usd) {
        (true, _) => { said.push(format!("{} takes jobs only within its free usage (`superci runners update {} --monthly-usd=N` lets it spend).", superci_core::plane::cloud_name(&p.cloud), p.cloud)); Some(json!({ "cloud": p.cloud, "free_only": true, "spent_usd": v.spend(&p.cloud) })) }
        (false, Some(cap)) => { said.push(format!("{} spent ${:.2} this month, of {} allowed (`superci runners update {} --monthly-usd=N`).", superci_core::plane::cloud_name(&p.cloud), v.spend(&p.cloud), superci_core::plane::dollars(cap), p.cloud)); Some(json!({ "cloud": p.cloud, "monthly_usd": cap, "spent_usd": v.spend(&p.cloud) })) }
        (false, None) => None,
    }).collect();
    let data = json!({ "aws_account": aws.then(|| json!({ "monthly_usd": month, "daily_usd": day, "spent_usd": v.spend_account("aws"), "spent_today_usd": v.spend_today_account("aws"),
        "aws_budget": routing.aws_budget.as_ref().map(|b| if b.stop { "stops" } else { "emails" }) })), "accounts": accounts, "providers": pools });
    (said, data)
}

/// What was spent on machines today (UTC) and the day's limit, in a line.
fn day_line(spent: f64, cap: Option<f64>) -> String {
    match cap { Some(cap) => format!("Today (UTC): ${spent:.2} of {} allowed.", superci_core::plane::dollars(cap)), None => format!("Today (UTC): ${spent:.2}; no limit for a day is set.") }
}

/// What was spent on machines this month and the limit it counts against, in a line.
/// An account's provider: its own record's, else the account's word (aws, cloudflare, modal).
fn provider_word(v: &PlaneView, account: &str) -> String { v.records().accounts.iter().find(|a| a.name == account).map_or(account.to_string(), |a| a.provider.clone()) }

/// An account's month, estimated: its machines at this month's pace so far, and its plan's own fee when said.
fn bill_line(v: &PlaneView, account: &str) -> String {
    let plan = v.routing().account_plan.get(account).cloned();
    let b = superci_core::catalog::month_bill(&provider_word(v, account), plan.as_deref(), v.spend_account(account), now_ms());
    match (b.fee, plan) {
        (Some((name, fee)), _) => format!("This month, estimated: ${:.2} (machines ${:.2} at this pace, {name} plan ${fee:.2}).", b.usd, b.machines_usd),
        (None, Some(p)) => format!("This month, estimated: ${:.2} for machines at this pace ({p} has no fee of its own).", b.machines_usd),
        (None, None) => format!("This month, estimated: ${:.2} for machines at this pace (no plan said: `--plan=ID` adds its fee).", b.machines_usd),
    }
}

fn month_line(whose: &str, spent: f64, cap: Option<f64>) -> String {
    match cap { Some(0.0) => format!("{whose} spent ${spent:.2} on machines this month, and is free only: its jobs go only where they cost nothing."), Some(cap) => format!("{whose} spent ${spent:.2} on machines this month, of {} allowed.", superci_core::plane::dollars(cap)), None => format!("{whose} spent ${spent:.2} on machines this month; no limit is set.") }
}

/// `superci dashboard`, `superci server`, `superci login [cloud]` and `superci connections create github`: the dashboard, or the dashboard opened
/// for the one thing a person does in the browser (it ends when that is done). None: not one of these.
pub fn in_browser(args: &Args) -> Option<Result<()>> {
    let open = !args.has("no-browser");
    if !matches!((args.word(0), args.word(1), args.word(2)), ("dashboard" | "server", "", _) | ("join", _, _) | ("login", _, _) | ("connections", "create", "github")) { return None }
    if args.word(0) == "server" { return Some(for_a_team(args)) }
    // (Let in at a control plane on a server: its dashboard is what comes next. Else, and for a program, a command as any.)
    if args.word(0) == "join" {
        if !open || args.has("json") || args.has("dry-run") { return None }
        return Some(people::with_code(args, args.get("code")?).and_then(|done| {
            done.said.iter().for_each(|line| println!("{line}"));
            Dashboard::signed_in(done.data["workspace"].as_str().and_then(store::Store::of)).serve(open, false).map_err(Fail::from)
        }))
    }
    // The dashboard serves every workspace: with several and none named it opens on the list of them.
    if args.word(0) == "dashboard" {
        // (Its own is on this computer alone.)
        if args.get("url").or(args.get("listen")).is_some() { return Some(usage("For a team it is `superci server --url=https://ci.acme.dev`. `superci dashboard` opens yours, on this computer.")) }
        return Some(match which_workspace(args, false) {
            Ok(Which::One(name)) => { IN.with(|w| *w.borrow_mut() = name); let d = signed_in(); people::elsewhere(&d, args).unwrap_or_else(|| d.serve(open, false).map_err(Fail::from)) }
            Ok(Which::Several(_)) => Dashboard::signed_in(None).serve(open, true).map_err(Fail::from),
            Err(e) => Err(e),
        })
    }
    if let Err(e) = enter(args) { return Some(Err(e)) }
    match (args.word(0), args.word(1)) {
        ("login", cloud) => {
            let cloud: Option<&'static str> = match cloud {
                "" => None,
                c => match CLOUDS.iter().find(|k| **k == c) { Some(k) => Some(*k), None => return Some(usage("Say which: `superci login aws`, `cloudflare` or `modal`.")) },
            };
            let mut d = signed_in();
            if let Some(there) = people::elsewhere(&d, args) { return Some(there) }
            // `--add`: one more AWS account or Modal workspace beside those signed in to (it replaces none).
            let add = args.has("add") && matches!(cloud, Some("aws" | "modal"));
            let there = match cloud { Some(c) => d.signed_in_as().is_some_and(|s| s.to_lowercase().contains(c)), None => d.signed_in_as().is_some() };
            if there && !add {
                println!("SuperCI is signed in on this computer: {}. `superci logout` removes it.{}", d.signed_in_as().unwrap_or_default(), match cloud { Some("aws") => " `superci login aws --add` signs in to another AWS account beside it.", Some("modal") => " `superci login modal --add` signs in to another Modal workspace beside it.", _ => "" });
                return Some(Ok(()))
            }
            d.adding = add;
            Some(d.for_task(Task::Login(cloud)).serve(open, false).map_err(Fail::from))
        }
        // (The rest: `superci connections create github OWNER`.)
        _ => Some((|| {
            let owner = args.word(3);
            if owner.is_empty() { return usage("Say whose repositories: `superci connections create github OWNER` (an organization, or your own GitHub name).") }
            let d = ready()?;
            let plane = in_use(&d)?;
            // GitHub shows the page that creates an organization's App to its owners only: what to send one.
            let note = crate::dashboard::owner_note(owner, &plane.place());
            if args.has("dry-run") { println!("Would open GitHub in the browser, for a person to create the App for {owner} and choose its repositories. Nothing was changed.\nOnly an owner of {owner} can create it. A note to send one:\n\n{note}"); return Ok(()) }
            println!("Only an owner of {owner} can create its App (GitHub shows anyone else a 404). Not an owner? `superci connections create github {owner} --dry-run` prints a note to send one.");
            d.for_task(Task::GitHub { login: owner.to_string(), host: args.get("host").unwrap_or_default().to_string(), started: false, done: false }).serve(open, false).map_err(Fail::from)
        })()),
    }
}

/// `superci server --url=…`: one workspace's dashboard, served to a team until it is stopped (see `team`).
#[cfg(feature = "computer")]
fn for_a_team(args: &Args) -> Result<()> {
    match which_workspace(args, false)? { Which::One(name) => IN.with(|w| *w.borrow_mut() = name), Which::Several(all) => return Err(several_workspaces(&all, false)) }
    let d = signed_in();
    // (Served from elsewhere: said before they are asked where people would open it.)
    if let Some(there) = people::elsewhere(&d, args) { return there }
    let Some(url) = args.get("url") else { return usage("Say where people open it: `superci server --url=https://ci.acme.dev`.") };
    crate::team::serve(d, url, args.get("listen").unwrap_or(crate::team::LISTENS)).map_err(Fail::from)
}
#[cfg(not(feature = "computer"))]
fn for_a_team(_: &Args) -> Result<()> { Err("The dashboard is not served from here.".into()) }

/// What an AWS account allows, in lines: what kind of account it is for SuperCI, its regions, spot and on-demand, and
/// how many vCPUs it may run.
pub fn aws_look_lines(account: &str, who: &str, look: &crate::aws::Look) -> Vec<String> {
    use crate::aws::{Answer, Kind};
    let whose = |a: &Answer| match a {
        Answer::Allowed => "allowed".to_string(),
        Answer::Refused(r) => format!("refused by {}", refused_by(r)),
        Answer::Unknown(e) => format!("not known (AWS answered: {})", e.chars().take(140).collect::<String>()),
    };
    let mut out = vec![format!("AWS account   {account}{}", if who.is_empty() { String::new() } else { format!(" · signed in as {who}") })];
    out.push(format!("Kind          {}", match look.kind() {
        Kind::Open => "open: nothing SuperCI does is refused".to_string(),
        Kind::Unanswered => format!("not known: AWS did not answer ({})", look.unanswered().unwrap_or_default().chars().take(140).collect::<String>()),
        Kind::Project { region, activated: false } => format!("an AWS project (AWS's new sign-up): it works in {region} only, and spot machines are refused"),
        Kind::Project { region, activated: true } => format!("an AWS project (AWS's new sign-up): it works in {region} only, with spot machines"),
        Kind::Restricted => "restricted: some regions or spot machines are refused".to_string(),
    }));
    let allowed = look.allowed_regions();
    let refused: Vec<&(String, Answer)> = look.regions.iter().filter(|(_, a)| !a.allowed()).collect();
    out.push(format!("Regions       {}", if allowed.is_empty() { "none allowed".to_string() } else { format!("allowed: {}", allowed.join(", ")) }));
    // Refusals alike are said once, with their regions.
    let mut said: Vec<(String, Vec<&str>)> = vec![];
    for (region, answer) in refused { let why = whose(answer); match said.iter_mut().find(|(w, _)| *w == why) { Some((_, regions)) => regions.push(region), None => said.push((why, vec![region])) } }
    for (why, regions) in said { out.push(format!("              {why}: {}", regions.join(", "))) }
    if !look.not_enabled.is_empty() { out.push(format!("              not turned on in this account: {} (AWS's console: Account → AWS Regions)", look.not_enabled.join(", "))) }
    let at = look.asked_in.as_deref().map(|r| format!(" (asked in {r})")).unwrap_or_default();
    if let Some(spot) = &look.spot { out.push(format!("Spot          {}{at}", whose(spot))) }
    if let Some(on_demand) = &look.on_demand { out.push(format!("On-demand     {}{at}", whose(on_demand))) }
    let cpus = |n: Option<u32>| n.map(|n| format!("{n} vCPUs")).unwrap_or_else(|| "not known".into());
    if look.asked_in.is_some() { out.push(format!("At once       spot {} · on-demand {}", cpus(look.spot_cpus), cpus(look.on_demand_cpus))) }
    // Few enough to hold jobs back (a new account's): where to ask AWS for more.
    if let Some((cpus, link)) = look.low_limit() { out.push(format!("              {cpus} vCPUs is {} of the default size at a time. Ask AWS for more: {link}", if cpus < 8 { "one job".to_string() } else { format!("{} jobs", cpus / 4) })) }
    let without = look.regions_without_image();
    if !without.is_empty() { out.push(format!("Runner image  not in {}: jobs cannot start there until it is copied in", without.join(", "))) }
    if let Some(org) = &look.organization_id {
        let managed = look.management_account.as_deref().filter(|m| *m != account);
        out.push(format!("Organization  {org}{}", match managed { Some(m) => format!(", managed from account {m}: its policies are not this account's to read or change"), None => ", managed from this account".to_string() }));
    }
    out
}

/// Whose rule a refusal is, in words.
fn refused_by(r: &superci_core::aws::Refusal) -> String {
    use superci_core::aws::By;
    let policy = r.policy_id().map(|p| format!(" {p}")).unwrap_or_default();
    match r.by {
        By::Organization => format!("your AWS organization's policy{policy}{}", r.management_account().map(|a| format!(" (management account {a})")).unwrap_or_default()),
        By::OrganizationResources => format!("your AWS organization's resource policy{policy}"),
        By::Boundary => "the permissions boundary of the role signed in as".to_string(),
        By::Identity => "the permissions of the role signed in as".to_string(),
        By::Session => "this sign-in's session policy".to_string(),
        By::Resource => "the resource's own policy".to_string(),
        By::Unsaid => "AWS, which did not say whose rule it is".to_string(),
    }
}

fn status_lines(v: &Value) -> Vec<String> {
    let mut out = vec![format!("Signed in     {}", v["signed_in"].as_str().unwrap_or_default())];
    for note in v["ended"].as_array().into_iter().flatten() { out.push(format!("              {}", note.as_str().unwrap_or_default())) }
    if v["workspaces"].as_u64().unwrap_or(0) > 1 { out.insert(0, format!("Workspace     {}", v["workspace"].as_str().unwrap_or_default())) }
    let p = &v["control_plane"];
    if p.is_null() { out.push(format!("Control plane none found in the clouds signed in to. {}", NO_PLANE.trim_start_matches("There is no control plane yet. "))); return out }
    let s = |x: &Value| x.as_str().unwrap_or_default().to_string();
    out.push(format!("Control plane {} · {}{}", s(&p["where"]), p["version"].as_str().unwrap_or("not answering"), p["update_to"].as_str().map(|to| format!(" (update to {to}: `superci planes update`)")).unwrap_or_default()));
    out.push(format!("Address       {}", s(&p["url"])));
    let needs: Vec<&str> = [("repositories", "repositories (`superci connections create github OWNER`)"), ("runners", "a runner provider (`superci runners create aws`)")].into_iter().filter(|(k, _)| p[k] != true).map(|(_, says)| says).collect();
    out.push(format!("Jobs can run  {}", if p["ready"] == true { "yes".to_string() } else if needs.is_empty() { "not now: its control plane does not answer".to_string() } else { format!("not yet: it needs {}", needs.join(" and ")) }));
    let st = &v["status"];
    if st.is_null() { out.push("Its jobs could not be read just now (it did not answer with this machine's key yet). Try again in a moment.".into()); return out }
    // (A public repository allowed whose organization's runner group refuses public repositories: its jobs would wait.)
    for b in st["public_blocked"].as_array().into_iter().flatten() {
        let repos: Vec<&str> = b["repos"].as_array().into_iter().flatten().filter_map(|r| r.as_str()).collect();
        out.push(format!("Public jobs   would wait: {}'s runner group does not allow public repositories ({}); allow them at {}", s(&b["owner"]), repos.join(", "), s(&b["page"])));
    }
    // (Runs held up by a route job GitHub gave to no runner.)
    for (said, w) in crate::dashboard::routes_waiting(st) { out.push(format!("Route jobs    {said} ({})", w["page"].as_str().or(w["link"].as_str()).unwrap_or_default())) }
    // (Jobs that wait for a label it answers to no more.)
    for (said, w) in crate::dashboard::labels_gone(st) { let label = w["label"].as_str().unwrap_or_default(); out.push(format!("Old label     {said} (`superci labels create {label}`, or `superci labels ignore {label}` if other runners take its jobs)")) }
    // (Another SuperCI whose machines take these jobs.)
    if let Some((label, said)) = crate::dashboard::taken_beside(st) { out.push(format!("Two SuperCIs  {said} Add it with `superci labels create NAME`, name it in your workflows, then `superci labels delete {label} --confirm`.")) }
    let jobs = st["jobs"].as_array().cloned().unwrap_or_default();
    let count = |states: &[&str]| jobs.iter().filter(|j| states.contains(&j["state"].as_str().unwrap_or_default())).count();
    out.push(format!("Jobs          {} listed · {} running · {} starting · {} waiting", jobs.len(), count(&["running"]), count(&["launching", "launched"]), count(&["waiting"])));
    // What a cloud said beside its answers: a client release it will stop taking, which a newer SuperCI answers.
    for c in st["cloud_says"].as_array().into_iter().flatten() {
        out.push(format!("{:<14}{} (a newer SuperCI answers it: update it, then `superci planes update`)", format!("{} says", superci_core::plane::cloud_name(c["cloud"].as_str().unwrap_or_default())), c["said"].as_str().unwrap_or_default()));
    }
    // A kind of image whose pinned build its maker deleted: jobs boot a build no SuperCI was tested with.
    for i in st["images_left"].as_array().into_iter().flatten() {
        out.push(format!("Image         RunsOn no longer has the {} image this SuperCI was tested with; jobs use its oldest one left, of {}. Update SuperCI, then `superci planes update`.",
            crate::view::image_kind_name(i["kind"].as_str().unwrap_or_default()), crate::aws::build_day(i["used"].as_str().unwrap_or_default())));
    }
    // Modal's Functions (`superci runners order modal-functions modal`): what their preemptions came to this month.
    if let Some(line) = preempted_words(st) { out.push(format!("Preempted     {line}")) }
    out
}

/// Modal Functions preempted this month and jobs run again for it, when Modal runs any as Functions or one was.
fn preempted_words(st: &Value) -> Option<String> {
    let records = crate::view::records_in(st);
    let functions = st["routing"]["order"].as_array().is_some_and(|o| o.iter().any(|p| p["off"] != true && p["cloud"].as_str().is_some_and(|c| records.modal_function(c))));
    let (month, rerun) = (st["preempted"]["month"].as_u64()?, st["preempted"]["rerun"].as_u64().unwrap_or(0));
    (functions || month > 0).then(|| format!("{month} Modal Function{} this month · {rerun} job{} run again", if month == 1 { "" } else { "s" }, if rerun == 1 { "" } else { "s" }))
}

/// `superci workspaces …`: the workspaces kept on this machine. Each is read from its own folder; no cloud is asked.
fn workspaces(args: &Args) -> Result<Done> {
    let w = |i: usize| args.word(i);
    let root = store::root().ok_or("SuperCI keeps nothing on this machine (it has no home folder).")?;
    let id = w(2).trim().to_lowercase();
    let known = |id: &str| if store::workspaces_in(&root).iter().any(|n| n == id) { Ok(()) } else { Err(Fail::Failed(format!("There is no workspace with the id {id} on this machine (`superci workspaces list`)."))) };
    match w(1) {
        "list" => {
            let all = store::listed(&root, None);
            // Another one that looks after the same CI (a duplicate).
            let twin = |l: &store::Listed| all.iter().find(|o| o.id != l.id && !l.plane_id.is_empty() && o.plane_id == l.plane_id).map(|o| o.id.clone());
            let line = |l: &store::Listed| {
                let mut parts: Vec<String> = vec![];
                if !l.name.is_empty() { parts.push(l.name.clone()) }
                parts.extend(l.hosts.iter().map(|(kind, name)| format!("{} {name}", if kind == "gitlab" { "GitLab" } else { "GitHub" })));
                if !l.place.is_empty() { parts.push(l.place.clone()) }
                if !l.signed_in { parts.push(if l.place.is_empty() { "nothing set up yet".into() } else { "signed out".into() }) }
                if let Some(twin) = twin(l) { parts.push(format!("same CI as {twin}")) }
                format!("{:<24} {}", l.id, parts.join(" · "))
            };
            let said = if all.is_empty() { vec!["None yet: the first one (default) is made when you sign in (`superci login`).".to_string()] } else { all.iter().map(line).collect() };
            let data: Vec<Value> = all.iter().map(|l| json!({ "id": l.id, "name": l.name, "hosts": l.hosts.iter().map(|(kind, name)| json!({ "kind": kind, "name": name })).collect::<Vec<_>>(), "control_plane": l.place, "plane_id": l.plane_id, "same_as": twin(l), "signed_in": l.signed_in })).collect();
            Ok(Done { said, data: json!({ "workspaces": data }) })
        }
        "create" => {
            // Its name, as typed (several words are one name); its id is made from it.
            let name = args.words[2.min(args.words.len())..].join(" ");
            if name.is_empty() { return usage("Give it a name: `superci workspaces create AcmeCI`.") }
            // (A name that is valid always gives an id.)
            let id = superci_core::spec::valid_name(&name).and_then(|_| store::id_from(&name))?;
            if root.join("workspaces").join(&id).exists() { return Err(format!("There is a workspace with the id {id} already. Give this one another name.").into()) }
            if let Some(done) = dry(args, &format!("make an empty workspace called {name}, with the id {id}"), "workspaces", &[]) { return Ok(done) }
            store::Store::under(&root, &id).set_about(&store::About { name: name.clone(), ..Default::default() })?;
            Ok(Done { said: vec![format!("The workspace {name} is made, with nothing in it yet. Its id is {id}."), format!("Sign in to its clouds: `superci login --workspace={id}`, or open it: `superci dashboard --workspace={id}`.")], data: json!({ "ok": true, "workspace": id, "name": name }) })
        }
        // A CI found in its signed-in clouds, taken as its own (while it has none).
        "update" if args.get("plane").is_some() => {
            if id.is_empty() { return usage("Say which: `superci workspaces update ID --plane=PLANE`.") }
            known(&id)?;
            let plane = args.get("plane").unwrap_or_default().trim().to_string();
            if let Some(done) = dry(args, &format!("have the workspace {id} look after the control plane {plane}"), "workspaces", &[]) { return Ok(done) }
            let mut d = Dashboard::signed_in(Some(store::Store::under(&root, &id)));
            d.all()?;
            let said = d.join(&plane).map_err(|(_, e)| format!("{e}. Its CIs: `superci planes list --workspace={id}`."))?;
            Ok(Done { said: vec![said], data: json!({ "ok": true, "workspace": id, "plane": plane }) })
        }
        "update" => {
            let Some(to) = args.get("id").map(|n| n.trim().to_lowercase()) else { return usage("Say its new id: `superci workspaces update ID --id=NEW` (or the CI it looks after: `--plane=PLANE`).") };
            if id.is_empty() { return usage("Say which: `superci workspaces update ID --id=NEW`.") }
            known(&id)?;
            store::valid_id(&to)?;
            if let Some(done) = dry(args, &format!("give the workspace {id} the id {to}"), "workspaces", &[]) { return Ok(done) }
            store::rename(&root, &id, &to)?;
            Ok(Done { said: vec![format!("The workspace {id} has the id {to} now.")], data: json!({ "ok": true, "workspace": to }) })
        }
        "delete" => {
            if id.is_empty() { return usage("Say which: `superci workspaces delete ID --confirm`.") }
            let would = format!("sign the workspace {id} out and forget it on this machine; nothing in its clouds is deleted");
            confirmed(args, &would)?;
            known(&id)?;
            if let Some(done) = dry(args, &would, "workspaces", &[]) { return Ok(done) }
            let store = store::Store::under(&root, &id);
            // As `superci logout` does there first (its key leaves its control plane, Cloudflare ends its sign-in).
            let mut said = Dashboard::signed_in(Some(store.clone())).logout()?;
            said.retain(|line| line != "Nothing was kept on this machine.");
            store.forget()?;
            said.push(format!("The workspace {id} is forgotten on this machine. Nothing in its clouds was deleted."));
            Ok(Done { data: json!({ "ok": true, "done": said }), said })
        }
        "" => usage("`superci workspaces` takes an operation."),
        operation => usage(format!("`{operation}` is not an operation of `superci workspaces`.")),
    }
}

/// What a list's page asks: its filter (checked against `fields` here, as the control plane checks it), how many,
/// and the id to go on after.
fn page_asked(args: &Args, fields: &[superci_core::filter::Field], runs: bool) -> Result<(String, usize, Option<String>)> {
    let filter = args.get("filter").unwrap_or_default().to_string();
    if let Err(e) = superci_core::filter::parse(&filter, fields, now_ms()) { return usage(format!("--filter: {e}.")) }
    let limit = match args.get("limit") {
        None => superci_core::plane::PAGE.0,
        Some(n) => match n.parse::<usize>().ok().filter(|n| (1..=superci_core::plane::PAGE.1).contains(n)) { Some(n) => n, None => return usage(format!("--limit is 1 to {}.", superci_core::plane::PAGE.1)) },
    };
    let after = args.get("after").map(str::to_string);
    if after.as_deref().is_some_and(|a| !superci_core::plane::after_valid(a, runs)) { return usage("--after takes an id, as the list gives them.") }
    Ok((filter, limit, after))
}

/// How a page of a list ends: the command for the next, or (an older control plane) what it gives.
fn page_end(list: &str, (filter, limit, _): &(String, usize, Option<String>), more: bool, next: &Value, older: bool) -> Vec<String> {
    if older { return vec![format!("(Its latest {list} only: an older control plane. `superci planes update` lists them all, page by page.)")] }
    if !more { return vec![] }
    let filter = if filter.is_empty() { String::new() } else { format!(" --filter='{filter}'") };
    let limit = if *limit == superci_core::plane::PAGE.0 { String::new() } else { format!(" --limit={limit}") };
    // (A run's id, or for runs where a page's reading stopped: as it is given, either way.)
    vec![format!("More: superci {list} list{filter}{limit} --after={}", next.as_str().map_or_else(|| next.to_string(), str::to_string))]
}

/// A page of jobs, the newest first, as `--filter`, `--limit` and `--after` ask.
fn jobs(page: &(String, usize, Option<String>)) -> Result<Done> {
    let mut d = signed_in();
    let (v, key) = look(&mut d)?;
    let (got, more, next, older) = crate::dashboard::list_page(&v, &key, "/jobs", page)?;
    let jobs: Vec<Value> = got.iter().map(job_words).collect();
    let mut said = jobs.iter().map(job_line).collect::<Vec<_>>();
    if said.is_empty() { said.push(if page.0.is_empty() { "No jobs yet.".into() } else { "No jobs hold to that filter.".into() }) }
    said.extend(page_end("jobs", page, more, &next, older));
    // (Jobs that wait for a label it answers to no more: in no list, for none is its own until the label is back.)
    let gone = crate::dashboard::labels_gone(&v.status.clone().unwrap_or_default());
    said.extend(gone.iter().map(|(said, _)| said.clone()));
    Ok(Done { said, data: json!({ "jobs": jobs, "has_more": more, "next": next, "waiting_for_labels": gone.iter().map(|(_, w)| w).collect::<Vec<_>>() }) })
}

/// A job in a line: its id, how it stands, what it is, and (its runner, how long, its cost, why it failed or waits).

fn run_line(r: &Value) -> String {
    let count = r["jobs"].as_u64().unwrap_or_default();
    let (title, sub) = crate::dashboard::run_names_as(r, true);
    let tail: Vec<String> = [format!("{count} {}", if count == 1 { "job" } else { "jobs" }), r["duration_ms"].as_u64().map(crate::dashboard::span).unwrap_or_default(),
        r["cost_usd"].as_f64().map(|c| format!("${c:.3}")).unwrap_or_default(), r["last_said"].as_str().unwrap_or_default().to_string()].into_iter().filter(|t| !t.is_empty()).collect();
    format!("{:<12} {:<9} {} · {}  ({})", r["id"].as_u64().unwrap_or_default(), r["status"].as_str().unwrap_or_default(), title, sub, tail.join(" · "))
}

fn job_line(j: &Value) -> String {
    let s = |k: &str| j[k].as_str().unwrap_or_default().to_string();
    let (title, sub) = crate::dashboard::job_title_as(j, true);
    let tail: Vec<String> = [s("machine_words"), j["duration_ms"].as_u64().map(crate::dashboard::span).unwrap_or_default(), j["cost_usd"].as_f64().map(|c| format!("${c:.3}")).unwrap_or_default(), s("why"), s("choice")]
        .into_iter().filter(|t| !t.is_empty()).collect();
    format!("{:<12} {:<9} {} · {}{}", j["id"].as_u64().unwrap_or_default(), s("status"), title, sub, if tail.is_empty() { String::new() } else { format!("  ({})", tail.join(" · ")) })
}

/// The CI's queues (the default one first) and the default's name, as the control plane says them (one that did not
/// answer: said so).
/// (Said: the default queue's runners as its jobs are placed, the order with what was connected since after it, as
/// Routing lists them. A change writes back `queues_kept`: the control plane keeps the default queue's runners itself.)
fn queues_of(v: &PlaneView) -> (Vec<superci_core::plane::Queue>, String) {
    let (mut queues, default) = queues_kept(v);
    let order: Vec<String> = v.order().into_iter().filter(|p| !p.off).map(|p| p.cloud).collect();
    queues.iter_mut().filter(|q| q.name == default).for_each(|q| q.order = order.clone());
    (queues, default)
}

/// The queues as the control plane keeps them, for a change to write back.
fn queues_kept(v: &PlaneView) -> (Vec<superci_core::plane::Queue>, String) { crate::view::queues_in(&v.status.clone().unwrap_or_default(), &v.machine()) }

/// The queue `--queue=NAME` names for a new runner to join, at its end, instead of the default one: none for the default
/// (every new runner joins its order), or why there is none to join.
fn queue_to_join(queues: Vec<superci_core::plane::Queue>, default: &str, name: &str) -> std::result::Result<Option<superci_core::plane::Queue>, String> {
    let q = queues.into_iter().find(|x| x.name == name).ok_or_else(|| format!("{name} is no queue of this CI: make it first (`superci queues create {name}`)."))?;
    Ok((q.name != default).then_some(q))
}

/// A queue with a runner at its end (where it is not already).
fn joined(mut q: superci_core::plane::Queue, word: &str) -> superci_core::plane::Queue {
    if !q.order.iter().any(|w| w == word) { q.order.push(word.to_string()) }
    q
}

/// A queue changed by the flags given (each as `superci help queues` says; `none` clears one).
fn queue_given(args: &Args, mut q: superci_core::plane::Queue) -> Result<superci_core::plane::Queue> {
    let list = |v: &str| -> Vec<String> { if v == "none" { vec![] } else { v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect() } };
    let number = |flag: &str, now: Option<u32>| -> Result<Option<u32>> {
        match args.get(flag) { None => Ok(now), Some("none") => Ok(None), Some(v) => v.parse::<u32>().ok().filter(|n| *n > 0).map(Some).ok_or_else(|| Fail::Usage(format!("--{flag} is a whole number above 0, or none."))) }
    };
    let money = |flag: &str, now: Option<f64>| -> Result<Option<f64>> { let v = given_dollars(args, flag, now)?; Ok(v.parse::<f64>().ok()) };
    // (Its runners and its machine are the runners' and the machine's, by --queue: said where, never taken here.)
    if args.has("rows") { return usage(format!("A queue's runners are set with `superci runners order aws aws-on-demand --queue={}`.", q.name)) }
    if let Some(key) = superci_core::spec::KEYS.iter().find(|k| **k != "queue" && args.has(k)) { return usage(format!("A queue's machine is set with `superci machine update --{key}=… --queue={}`.", q.name)) }
    (q.max_cpu, q.max_minutes, q.max_jobs) = (number("max-cpu", q.max_cpu)?, number("max-minutes", q.max_minutes)?, number("max-jobs", q.max_jobs)?);
    (q.monthly_usd, q.daily_usd) = (if args.get("monthly-usd") == Some("free") { Some(0.0) } else { money("monthly-usd", q.monthly_usd)? }, money("daily-usd", q.daily_usd)?);
    if let Some(v) = args.get("pins") { q.pins = list(v) }
    for (flag, field) in [("repos", &mut q.allow.repos), ("branches", &mut q.allow.branches), ("tags", &mut q.allow.tags), ("events", &mut q.allow.events), ("workflows", &mut q.allow.workflows)] {
        if let Some(v) = args.get(flag) { *field = list(v) }
    }
    match args.get("forks") { None => {} Some("allow") => q.allow.forks = true, Some("refuse") => q.allow.forks = false, Some(_) => return usage("--forks is allow or refuse.") }
    match args.get("placement") { None => {} Some("order") => q.placement = None, Some("auto") => q.placement = Some("auto".into()), Some(_) => return usage("--placement is order or auto.") }
    // (Nothing for a minute: the cheapest, whatever the wait.)
    match args.get("minute-usd") { None => {} Some("none") => q.minute_usd = None, Some(v) => match v.parse::<f64>() { Ok(n) if n >= 0.0 && n.is_finite() => q.minute_usd = Some(n), _ => return usage("--minute-usd is dollars a minute of waiting is worth (0.05; 0 for the cheapest), or none.") } }
    Ok(q)
}

/// A queue in one line: its name (the default marked), its rows, what runs and waits now, its machine.
fn queue_line(q: &superci_core::plane::Queue, default: &str, status: &Value) -> String {
    let rows = if q.order.is_empty() { "no runners yet".to_string() } else { q.order.join(" → ") };
    let now = queue_now(&q.name, status);
    format!("{:<16} {}{}{}{}  ({})", q.name, rows, if q.name == default { "  · default" } else { "" }, if q.auto().is_some() { "  · auto" } else { "" }, if now.is_empty() { String::new() } else { format!("  · {now}") }, machine_words(&json!(q.machine)))
}

/// A queue's jobs running and waiting now, as words (empty: none).
pub fn queue_now(name: &str, status: &Value) -> String {
    let n = |k: &str| status["queue_jobs"][name][k].as_u64().unwrap_or(0);
    [(n("running"), "running"), (n("waiting"), "waiting")].iter().filter(|(c, _)| *c > 0).map(|(c, w)| format!("{c} {w}")).collect::<Vec<_>>().join(", ")
}

/// What Auto would have done with a queue's jobs this month, where it is not on (the status's `auto_would`), in a line.
pub fn auto_would_said(status: &Value, queue: &str) -> Option<String> {
    let w = &status["auto_would"][queue];
    let jobs = w["jobs"].as_u64().filter(|n| *n > 0)?;
    let (moved, usd, minutes) = (w["moved"].as_u64().unwrap_or(0), w["usd"].as_f64().unwrap_or(0.0), w["minutes"].as_f64().unwrap_or(0.0));
    if moved == 0 { return Some(format!("With Auto this month: the same rows for its {jobs} jobs weighed.")) }
    let less = |v: f64, unit: &dyn Fn(f64) -> String| if v >= 0.0 { format!("{} less", unit(v)) } else { format!("{} more", unit(-v)) };
    Some(format!("With Auto this month: {moved} of its {jobs} jobs weighed on other rows, {} and {}.", less(usd, &|u| format!("${u:.2}")), less(minutes, &|m| format!("{m:.0} minutes"))))
}

/// Where a queue's runners (`order`) have runner services: that they take its jobs only through a route job, which
/// lists each job with `job_label`.
fn route_line(status: &Value, order: &[String], job_label: &str) -> Option<String> {
    let xs = crate::view::route_services(status, order);
    if xs.is_empty() { return None }
    let names = crate::view::names_said(&xs.iter().map(|x| x.name).collect::<Vec<_>>());
    Some(format!("{names} {} its jobs only through a route job: a job `superci:` with `uses: {}` and a line per job in `with: {{ jobs: … }}` (`build: {job_label}`), each job's `runs-on` read from it (`superci help workflows`).", if xs.len() == 1 { "takes" } else { "take" }, superci_core::route::USES))
}

/// How a workflow names `job_label` for a queue whose runners are `order`: in `runs-on`; or, where they include a
/// runner service, which takes jobs only through a route job, in that route job (never offered in `runs-on` then).
fn label_named(status: &Value, order: &[String], job_label: &str) -> String {
    if crate::view::route_services(status, order).is_empty() { format!("`runs-on: {job_label}`") } else { format!("`{job_label}` in a route job") }
}

/// A queue as `superci queues retrieve` says it (`label`: the CI's).
fn queue_lines(q: &superci_core::plane::Queue, default: &str, status: &Value, label: &str) -> Vec<String> {
    let routed = !crate::view::route_services(status, &q.order).is_empty();
    let (put, after) = if routed { ("", " in a route job") } else { ("runs-on: ", "") };
    let mut said = vec![format!("{}{}: `{put}{label}/queue={}`{}{after}.", q.name, if q.name == default { " (the default)" } else { "" }, q.name, if q.name == default { format!(" or `{put}{label}`") } else { String::new() })];
    if !q.was.is_empty() { said.push(format!("Formerly {}: a label naming one fails, saying its name now.", q.was.join(", "))) }
    let now = queue_now(&q.name, status);
    if !now.is_empty() { said.push(format!("Now: {now}.")) }
    said.push(format!("Runners, in order: {}.", if q.order.is_empty() { format!("none yet (its jobs fail until one is added: `superci runners order aws --queue={}`)", q.name) } else { q.order.join(", ") }));
    said.extend(route_line(status, &q.order, &if q.name == default { label.to_string() } else { format!("{label}/queue={}", q.name) }));
    said.push(format!("Machine: {}.", machine_words(&json!(q.machine))));
    let n = |v: Option<u32>, unit: &str| v.map(|n| format!("{n} {unit}")).unwrap_or_else(|| "the CI's".into());
    let usd = |v: Option<f64>| v.map(superci_core::plane::dollars).unwrap_or_else(|| "no limit".into());
    said.push(format!("Largest machine: {}; longest job: {}; jobs at once: {}.", n(q.max_cpu, "CPUs"), n(q.max_minutes, "minutes"), q.max_jobs.map(|n| n.to_string()).unwrap_or_else(|| "no limit".into())));
    let spent = |key: &str| status[key][&q.name].as_f64().unwrap_or(0.0);
    let month = match q.monthly_usd { Some(0.0) => "free only".to_string(), cap => format!("{} a month", usd(cap)) };
    said.push(format!("Spend: {month} (${:.2} so far), {} a day (${:.2} today).", spent("queue_spend"), usd(q.daily_usd), spent("queue_spend_today")));
    let a = &q.allow;
    let who: Vec<String> = [("repositories", &a.repos), ("branches", &a.branches), ("tags", &a.tags), ("events", &a.events), ("workflows", &a.workflows)].iter().filter(|(_, l)| !l.is_empty()).map(|(what, l)| format!("{what} {}", l.join(", "))).collect();
    said.push(match q.auto() {
        Some(m) => format!("Placement: auto, where a job would come to least in money and minutes, a minute at {}.", superci_core::plane::dollars(m)),
        None => "Placement: the order, the first runner with room.".into(),
    });
    if q.auto().is_none() { said.extend(auto_would_said(status, &q.name)) }
    if !q.pins.is_empty() { said.push(format!("Pinned here, and run nowhere else: {}.", q.pins.join(", "))) }
    said.push(format!("Who may use it: {}; forks' pull requests {}.", if who.is_empty() { "any run this CI takes".to_string() } else { who.join("; ") }, if a.forks { "allowed" } else { "refused" }));
    said
}

pub fn machine_words(m: &Value) -> String {
    let machine: superci_core::spec::Spec = serde_json::from_value(m.clone()).unwrap_or_default();
    // (As a label would say it, for what a command can copy; and in words.)
    let said = machine.describe();
    if machine.pairs().is_empty() { "each provider's standard machine (Linux, x64)".into() } else { format!("{said} ({})", machine.label("").trim_start_matches('/').replace('/', ", ")) }
}

fn runners_of(d: &mut Dashboard) -> Result<Done> { Ok(runners_said(&view(d)?)) }

/// Runners in their order, a numbered line each, as `runners list` says them. (What is left of a credit two of them
/// share, a Modal account's sandboxes and functions, with the first.)
fn pool_lines<'a>(order: impl Iterator<Item = &'a Value>) -> Vec<String> {
    let mut said = std::collections::HashSet::new();
    order.enumerate().map(|(i, p)| format!("{}. {:<14} {}", i + 1, p["cloud"].as_str().unwrap_or_default(), pool_line(p, said.insert(p["account"].as_str()))).trim_end().to_string()).collect()
}

/// A runner in a line: where it starts machines, its jobs at once, its monthly limit, the minutes its jobs ran this
/// month, and what is left of a credit its account has each month (`credit`; a runner service's free amount has a line
/// of its own: `free_minutes_words`).
fn pool_line(p: &Value, credit: bool) -> String {
    [p["regions"].as_array().map(|r| format!("in {}", r.iter().filter_map(|r| r.as_str()).collect::<Vec<_>>().join(", "))).unwrap_or_default(),
        p["jobs_at_once"].as_u64().map(|n| format!("up to {n} jobs at once")).unwrap_or_else(|| if p["provider"] == superci_core::hosts::PROVIDER { "jobs at once: as many as its computers have room for" } else { "jobs at once: as many as its account allows" }.into()), p["monthly_usd"].as_f64().map(|n| format!("up to ${n} a month")).unwrap_or_default(),
        p["minutes"].as_u64().filter(|n| *n > 0).map(|n| format!("{n} minutes this month")).unwrap_or_default(),
        p["free"]["left"].as_f64().filter(|_| credit && superci_core::vendors::vendor(p["cloud"].as_str().unwrap_or_default()).is_none()).map(|left| format!("${left:.2} of its free credit left")).unwrap_or_default()]
        .into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join("  ")
}

pub(crate) fn runners_said(view: &PlaneView) -> Done {
    let st = view.status.clone().unwrap_or_default();
    let pools = view.order();
    let order: Vec<Value> = pools.iter().map(|p| json!({ "cloud": p.cloud, "provider": view.records().provider_of(&p.cloud), "account": view.records().account_of(&p.cloud), "taken_out": p.off, "max_jobs": p.max_jobs, "jobs_at_once": p.max_jobs.or_else(|| view.default_jobs_at_once(&p.cloud)), "monthly_usd": p.monthly_usd,
        "regions": if view.records().provider_of(&p.cloud) == "aws" { json!(view.pool_regions(p)) } else { Value::Null },
        "running": st["active"][&p.cloud].as_u64().unwrap_or(0), "spent_usd": st["spend"][&p.cloud].as_f64().unwrap_or(0.0),
        // (Null while they are added up after an update, and from a control plane of before they were counted. What is
        // free is its account's.)
        "minutes": if let used::Ran::Minutes(n) = used::ran(view, |place| place == p.cloud) { json!(n) } else { Value::Null },
        "free": used::month(view, view.records().account_of(&p.cloud), now_ms()).free.map(|f| json!({ "unit": if f.dollars { "usd" } else { "minutes" }, "used": f.used, "of": f.of, "left": f.left, "once": f.once })) })).collect();
    let mut said = pool_lines(order.iter().filter(|p| p["taken_out"] != true));
    // (Not in the default queue: in the other queues that have it, or in none.)
    let (queues, default) = queues_of(view);
    let out: Vec<String> = order.iter().filter(|p| p["taken_out"] == true).filter_map(|p| p["cloud"].as_str()).map(|w| held_by(w, &queues, &default)).collect();
    if !out.is_empty() { said.push(format!("Not in the default queue, {default}: {} (`superci runners order` with one named puts it there).", out.join(", "))) }
    if said.is_empty() { said.push("No runner provider yet: `superci runners create aws` (or cloudflare, or modal).".into()) }
    if let Some(line) = preempted_words(&st) { said.push(format!("Preempted: {line}.")) }
    said.extend(free_minutes_words(&st));
    let machine = serde_json::to_value(view.machine()).unwrap_or_default();
    // (By the label workflows name here: the first of the control plane's.)
    let kept: Vec<String> = pools.iter().filter(|p| !p.off).map(|p| p.cloud.clone()).collect();
    said.push(format!("{} gets: {}.", label_named(&st, &kept, &view.label()), machine_words(&machine)));
    said.extend(route_line(&st, &kept, &view.label()));
    Done { said, data: json!({ "ok": true, "order": order, "machine": machine, "aws_regions": view.aws_regions(), "aws_networks": st["aws_networks"], "cloudflare_location": st["cloudflare_location"], "cloudflare_image": st["cloudflare_image"] }) }
}

/// The queue `--queue=NAME` names, when it is another than the default one (None: the default queue's, as without
/// it), or why there is none.
fn queue_named(v: &PlaneView, args: &Args) -> std::result::Result<Option<superci_core::plane::Queue>, String> {
    let Some(name) = args.get("queue") else { return Ok(None) };
    let (queues, default) = queues_of(v);
    queue_to_join(queues, &default, name)
}

/// A queue's runners in its order, each with its limits, as `runners list` says the default queue's.
fn queue_runners(v: &PlaneView, q: &superci_core::plane::Queue) -> Done {
    let mut listed = runners_said(v);
    let all = listed.data["order"].as_array().cloned().unwrap_or_default();
    let order: Vec<Value> = q.order.iter().filter_map(|w| all.iter().find(|p| p["cloud"] == w.as_str()).cloned()).collect();
    let mut said = pool_lines(order.iter());
    if said.is_empty() { said.push(format!("No runner in {} yet: `superci runners order aws --queue={}`.", q.name, q.name)) }
    said.push(format!("{} gets: {}.", label_named(&v.status.clone().unwrap_or_default(), &q.order, &format!("{}/queue={}", v.label(), q.name)), machine_words(&serde_json::to_value(&q.machine).unwrap_or_default())));
    said.extend(route_line(&v.status.clone().unwrap_or_default(), &q.order, &format!("{}/queue={}", v.label(), q.name)));
    listed.said = said;
    listed.data = json!({ "ok": true, "queue": q.name, "order": order, "machine": q.machine });
    listed
}

/// A runner the default queue does not have, with the other queues that have it (or none), as `runners list` says it.
fn held_by(word: &str, queues: &[superci_core::plane::Queue], default: &str) -> String {
    let r#in: Vec<&str> = queues.iter().filter(|q| q.name != default && q.order.iter().any(|o| o == word)).map(|q| q.name.as_str()).collect();
    if r#in.is_empty() { format!("{word} (in no queue)") } else { format!("{word} (in {})", r#in.join(", ")) }
}

/// A queue as a change (to `name`) leaves it, said: the default queue's runners as its jobs are placed (`placed`, see
/// `queues_of`); another's, or a queue made the default just now, as kept.
fn as_placed(q: superci_core::plane::Queue, name: &str, default: &str, kept_default: &str, placed: &[superci_core::plane::Queue]) -> superci_core::plane::Queue {
    match placed.iter().find(|x| x.name == name) {
        Some(p) if q.name == default && name == kept_default => superci_core::plane::Queue { order: p.order.clone(), ..q },
        _ => q,
    }
}

/// The order with `word` taken out, for a runner made into another queue (`runners create … --queue`): the runners
/// left in it and those out of it, each in its place; none where it is out of it already, or is the only one there
/// (`true`: the default queue keeps one runner at least). One not in it yet is named as out too, the last: the control
/// plane writes a runner the order never had into it at its next look (see `Routing::with_connected`), which may well
/// come after this.
fn taken_out(now: &[superci_core::plane::Pool], word: &str) -> (Option<(Vec<String>, Vec<String>)>, bool) {
    let alone = !now.iter().any(|p| !p.off && p.cloud != word);
    if alone || now.iter().any(|p| p.cloud == word && p.off) { return (None, alone) }
    let (out, on): (Vec<_>, Vec<_>) = now.iter().partition(|p| p.off || p.cloud == word);
    let [on, mut out] = [on, out].map(|its| its.into_iter().map(|p| p.cloud.clone()).collect::<Vec<_>>());
    if !out.iter().any(|o| o == word) { out.push(word.to_string()) }
    (Some((on, out)), false)
}

/// Each vendor's free minutes for each owner, and what keeps it from taking jobs (its App not installed, its jobs
/// stalling): the setup check's words.
pub fn free_minutes_words(st: &Value) -> Vec<String> {
    let mut said = vec![];
    for o in st["label_rows"]["owners"].as_array().into_iter().flatten() {
        for v in o["vendors"].as_array().into_iter().flatten() {
            let word = v["vendor"].as_str().unwrap_or_default();
            // (Nothing free, and billed after use: it gets no jobs while its row is free only.)
            let x = superci_core::vendors::vendor(word);
            let never = x.is_some_and(|x| superci_core::vendors::nothing_free(x, now_ms()));
            let left = match (v["left"].as_f64(), v["credit_left"].as_f64()) {
                (Some(l), _) => format!("{:.0} free minutes left of {}", l.max(0.0), v["free"].as_str().unwrap_or_default()),
                (None, Some(c)) => format!("${:.2} of free credit left of {}{}", c.max(0.0), v["free"].as_str().unwrap_or_default(), x.map_or("", |x| superci_core::vendors::until_charged(x, now_ms()))),
                (None, None) if never => "nothing free, billed after use".to_string(),
                (None, None) => format!("{} ({})", match v["free"].as_str() { Some("none") => "nothing free", f => f.unwrap_or_default() }, x.map_or("not counted", |x| superci_core::vendors::past_it(x, now_ms()))),
            };
            // What it may spend past its free amount, and what it has (free only unless set).
            let pool = st["routing"]["order"].as_array().into_iter().flatten().filter_map(|p| serde_json::from_value::<superci_core::plane::Pool>(p.clone()).ok()).find(|p| p.cloud == word).unwrap_or_else(|| superci_core::plane::Pool::of(word));
            let mut line = format!("{} for {}: {left}{}", v["name"].as_str().unwrap_or_default(), o["owner"].as_str().unwrap_or_default(), x.map_or("", |x| crate::dashboard::vendor_kept(x, &pool, v)));
            if v["installed"] == false { line.push_str(&format!("; its App is not installed: {}", v["app"].as_str().unwrap_or_default())) }
            if let Some(at) = v["chosen_at"].as_str() { line.push_str(&format!("; its App is on chosen repositories only, a job of any other one waits: {at}")) }
            if v["stalled"] == true { line.push_str("; its jobs wait without starting, so it is passed over") }
            let past = if never { "" } else { " past its free amount" };
            line.push_str(&match (pool.free_only(), pool.monthly_usd) {
                (true, _) if never => format!("; free only, so it gets no jobs (`superci runners update {word} --monthly-usd=N` lets it spend)"),
                (true, _) => "; free only".to_string(),
                (false, Some(cap)) => format!("; up to {} a month{past}", superci_core::plane::dollars(cap)),
                (false, None) => format!("; no limit{past}"),
            });
            if let Some(past) = v["past_usd"].as_f64().filter(|p| *p > 0.0) { line.push_str(&format!(" (≈ ${past:.2} so far)")) }
            said.push(line);
        }
    }
    said
}

/// Which Gitea connection: the one said (by its name, or its address), or the only one. With several and none said, they
/// are named.
fn gitea_of(view: &crate::view::PlaneView, said: Option<&str>) -> Result<String> {
    let all = view.giteas().unwrap_or_default();
    let host = |u: &str| u.trim_start_matches("https://").trim_end_matches('/').to_string();
    let named = said.and_then(|s| all.iter().find(|(id, u)| (!id.is_empty() && id == s) || host(u) == host(s)));
    match (said, all.as_slice()) {
        (_, []) => Err("Gitea is not connected: `superci connections create gitea --url=https://git.example.com` (its token in SUPERCI_GITEA_TOKEN).".into()),
        (None, [(id, _)]) => Ok(id.clone()),
        _ if named.is_some() => Ok(named.map(|(id, _)| id.clone()).unwrap_or_default()),
        _ => usage(format!("Say which Gitea: {}.", all.iter().map(|(_, u)| host(u)).collect::<Vec<_>>().join(", "))),
    }
}

/// Where jobs come from: the GitHub accounts connected (with where each one's App is installed), the GitLabs and the
/// Giteas.
fn connections() -> Result<Done> {
    let view = view(&mut signed_in())?;
    let st = view.status.clone().unwrap_or_default();
    let mut said = vec![];
    for a in st["apps"].as_array().into_iter().flatten() {
        let installed = st["installations"].as_array().into_iter().flatten().filter(|i| i["app"] == a["id"]).map(|i| format!("{} ({} repositories)", i["account"].as_str().unwrap_or_default(), i["repositories"].as_str().unwrap_or("selected"))).collect::<Vec<_>>();
        said.push(format!("github  {}  {}", a["owner"].as_str().unwrap_or_default(), if installed.is_empty() { (if crate::dashboard::installed_unknown(a) { "GitHub does not say now where its App is installed" } else { "its App is not installed yet" }).to_string() } else { format!("installed on {}", installed.join(", ")) }));
    }
    let now = crate::dashboard::now_ms();
    said.extend(view.gitlabs().into_iter().map(|g| format!("gitlab  {}{}{}", g.1, if g.0.is_empty() { String::new() } else { format!("  ({})", g.0) },
        crate::view::gitlab_token_words(&view.gitlab_token(&g.0), now).map(|(_, w)| format!("  · {w}")).unwrap_or_default())));
    said.extend(view.giteas().into_iter().flatten().map(|(id, url)| format!("gitea  {url}{}", if id.is_empty() { String::new() } else { format!("  ({id})") })));
    if said.is_empty() { said.push("Nothing is connected: `superci connections create github OWNER`, or `superci connections create gitlab --url=https://gitlab.com` (its token in SUPERCI_GITLAB_TOKEN).".into()) }
    Ok(Done { said, data: json!({ "github": st["apps"], "installations": st["installations"], "gitlab": st["gitlabs"], "gitea": st["giteas"] }) })
}

fn planes() -> Result<Done> {
    let mut d = signed_in();
    let (views, used): (Vec<PlaneView>, usize) = d.all()?;
    // One live: it is the one in use. Several: each is live, and none is "the" one (commands name theirs).
    let several = views.iter().filter(|v| v.serves_its_own()).count() > 1;
    let list: Vec<Value> = views.iter().enumerate().map(|(i, v)| { let mut p = plane_json(v); p["in_use"] = (!several && i == used).into(); p["live"] = v.serves_its_own().into(); p }).collect();
    let mut said: Vec<String> = list.iter().map(|p| format!("{}  {:<44} {}{}", p["id"].as_str().unwrap_or_default(), p["where"].as_str().unwrap_or_default(), p["version"].as_str().unwrap_or("not answering"), if p["in_use"] == true { "  in use" } else if several && p["live"] == true { "  live" } else { "" })).collect();
    // Other CIs in the same clouds: listed apart, never this workspace's (a workspace looks after one CI).
    let found: Vec<Value> = d.found().into_iter().map(|(p, name, owners)| json!({ "id": p.plane_id(), "cloud": p.cloud(), "where": p.place(), "url": p.url(), "name": name, "owners": owners })).collect();
    if said.is_empty() && found.is_empty() { said.push(format!("No control plane in the clouds signed in to. {}", NO_PLANE.trim_start_matches("There is no control plane yet. "))) }
    if !found.is_empty() {
        said.push(if list.is_empty() { "Found in your signed-in clouds (`superci workspaces update ID --plane=PLANE` uses one in a workspace):".to_string() } else { "Other CIs in your signed-in clouds, not this workspace's:".to_string() });
        said.extend(found.iter().map(|f| format!("{}  {:<44} {}", f["id"].as_str().unwrap_or_default(), f["where"].as_str().unwrap_or_default(), f["name"].as_str().unwrap_or("not named"))));
    }
    // A sign-in that is over: said once, beside what the others reach.
    let notes = d.ended_notes();
    said.extend(notes.iter().cloned());
    let mut data = json!({ "control_planes": list, "found": found });
    if !notes.is_empty() { data["notes"] = json!(notes) }
    Ok(Done { said, data })
}

#[cfg(test)]
mod tests {
    /// How long ago, at each change of words; tests that failed as expected listed only past 30 (with 30 or fewer, each
    /// is among those that ran, listed there).
    /// A queue's lines as the CLI says them, what runs and waits in it now among them; the queue a new runner joins.
    /// What was asked for by its id: silence and a failure are errors, "none such" and an older control plane are nothing.
    #[test]
    fn a_thing_asked_for_by_its_id_is_not_gone_because_nothing_answered() {
        for e in ["the control plane did not answer (io: Connection refused)", "the control plane answered 500 Internal Server Error: its store did not answer"] { assert_eq!(by_id(Err(e.into())), Err(e.to_string())) }
        for e in ["the control plane answered 404 Not Found: nothing here", "A read key only reads."] { assert_eq!(by_id(Err(e.into())), Ok(Value::Null)) }
        assert_eq!(by_id(Ok(json!({ "job": null }))), Ok(json!({ "job": null })));
    }

    #[test]
    fn a_queue_is_said_with_what_runs_in_it_and_a_runner_joins_one_at_its_end() {
        use superci_core::plane::Queue;
        let status = json!({ "queue_jobs": { "release": { "running": 2, "waiting": 1 }, "standard": { "running": 0, "waiting": 3 } }, "queue_spend": { "release": 1.5 } });
        let release = Queue { name: "release".into(), order: vec!["aws".into(), "modal".into()], pins: vec!["acme/eu".into()], max_cpu: Some(16), max_minutes: Some(30), monthly_usd: Some(50.0), allow: superci_core::plane::Allow { tags: vec!["v*".into()], ..Default::default() }, ..Default::default() };
        let empty = Queue { name: "standard".into(), ..Default::default() };
        assert_eq!((queue_now("release", &status), queue_now("standard", &status), queue_now("nope", &status)), ("2 running, 1 waiting".to_string(), "3 waiting".to_string(), String::new()));
        assert!(queue_line(&release, "standard", &status).starts_with("release          aws → modal  · 2 running, 1 waiting  ("));
        assert!(queue_line(&empty, "standard", &json!({})).starts_with("standard         no runners yet  · default  ("));
        let lines = queue_lines(&release, "standard", &status, "acmeci");
        assert_eq!(lines[..2], ["release: `runs-on: acmeci/queue=release`.".to_string(), "Now: 2 running, 1 waiting.".into()]);
        assert!(lines.contains(&"Pinned here, and run nowhere else: acme/eu.".to_string()) && lines.contains(&"Who may use it: tags v*; forks' pull requests refused.".to_string()) && lines.contains(&"Spend: $50 a month ($1.50 so far), no limit a day ($0.00 today).".to_string())
            && lines.contains(&"Largest machine: 16 CPUs; longest job: 30 minutes; jobs at once: no limit.".to_string()) && lines.contains(&"Placement: the order, the first runner with room.".to_string()), "{lines:?}");
        // Auto: said in its lines and its line, at a minute's price (unless set, $0.05).
        let auto = Queue { placement: Some("auto".into()), ..release.clone() };
        assert!(queue_lines(&auto, "standard", &status, "acmeci").contains(&"Placement: auto, where a job would come to least in money and minutes, a minute at $0.05.".to_string()));
        assert!(queue_line(&auto, "standard", &status).starts_with("release          aws → modal  · auto  · 2 running"));
        // What Auto would have done this month, where it is not on.
        let would = json!({ "auto_would": { "release": { "jobs": 12, "moved": 5, "usd": 0.4, "minutes": -3.2 }, "standard": { "jobs": 2, "moved": 0, "usd": 0.0, "minutes": 0.0 } } });
        assert!(queue_lines(&release, "standard", &would, "acmeci").contains(&"With Auto this month: 5 of its 12 jobs weighed on other rows, $0.40 less and 3 minutes more.".to_string()));
        assert_eq!((auto_would_said(&would, "standard").as_deref(), auto_would_said(&would, "nope")), (Some("With Auto this month: the same rows for its 2 jobs weighed."), None));
        assert_eq!(auto_would_said(&json!({ "auto_would": { "q": { "jobs": 0, "moved": 0 } } }), "q"), None);
        assert_eq!(auto_would_said(&json!({ "auto_would": { "q": { "jobs": 1, "moved": 1, "usd": -0.01, "minutes": 2.0 } } }), "q").as_deref(), Some("With Auto this month: 1 of its 1 jobs weighed on other rows, $0.01 more and 2 minutes less."));
        assert!(!queue_lines(&auto, "standard", &would, "acmeci").iter().any(|l| l.starts_with("With Auto")));
        assert!(queue_lines(&Queue { minute_usd: Some(0.5), ..auto }, "standard", &status, "acmeci").contains(&"Placement: auto, where a job would come to least in money and minutes, a minute at $0.50.".to_string()));
        assert_eq!(queue_lines(&empty, "standard", &json!({}), "acmeci")[..2], ["standard (the default): `runs-on: acmeci/queue=standard` or `runs-on: acmeci`.".to_string(), "Runners, in order: none yet (its jobs fail until one is added: `superci runners order aws --queue=standard`).".into()]);
        // Runner services in a queue: they take its jobs only through a route job, said with its label (the
        // default's, its label alone); one with none says nothing of it.
        let vendor = Queue { name: "vendor".into(), order: vec!["blacksmith".into(), "aws".into(), "github".into(), "blacksmith".into()], ..Default::default() };
        let said = queue_lines(&vendor, "standard", &json!({}), "acmeci");
        assert_eq!(said[0], "vendor: `acmeci/queue=vendor` in a route job.");
        assert_eq!(said[2], format!("Blacksmith and GitHub take its jobs only through a route job: a job `superci:` with `uses: {}` and a line per job in `with: {{ jobs: … }}` (`build: acmeci/queue=vendor`), each job's `runs-on` read from it (`superci help workflows`).", superci_core::route::USES), "{said:?}");
        let standard = queue_lines(&Queue { name: "standard".into(), ..vendor.clone() }, "standard", &json!({}), "acmeci");
        assert!(standard[2].starts_with("Blacksmith and GitHub take") && standard[2].contains("(`build: acmeci`)"), "{standard:?}");
        assert!(queue_lines(&Queue { order: vec!["github".into()], ..vendor.clone() }, "standard", &json!({}), "acmeci")[2].starts_with("GitHub takes its jobs only through a route job"));
        assert!(!lines.iter().any(|l| l.contains("route job")));
        assert_eq!([crate::view::names_said(&[]), crate::view::names_said(&["A", "B", "C"])], ["", "A, B and C"]);
        // Joining: the default's order takes every new runner (nothing more); another queue, at its end, once.
        let queues = vec![empty.clone(), release.clone()];
        // A runner made into another queue is taken out of the order, which is the default queue's, and named as out
        // where it is not in it yet: not where it is out of it already, nor where it is the only one there.
        let pool = |w: &str, off: bool| superci_core::plane::Pool { off, ..superci_core::plane::Pool::of(w) };
        let now = [pool("aws", false), pool("cloudflare", true), pool("modal", false)];
        assert_eq!(taken_out(&now, "modal"), (Some((vec!["aws".to_string()], vec!["cloudflare".to_string(), "modal".into()])), false));
        assert_eq!((taken_out(&now, "cloudflare"), taken_out(&now, "daytona")), ((None, false), (Some((vec!["aws".to_string(), "modal".into()], vec!["cloudflare".to_string(), "daytona".into()])), false)));
        assert_eq!(taken_out(&[pool("modal", false), pool("cloudflare", true)], "modal"), (None, true));
        // (Each stays in its place among those out: a runner before its Functions.)
        assert_eq!(taken_out(&[pool("aws", false), pool("modal", false), pool("modal-functions", true)], "modal"), (Some((vec!["aws".to_string()], vec!["modal".to_string(), "modal-functions".into()])), false));
        // Said after a change: the default queue's runners as placed (renamed too), another's or one made the default
        // just now as kept; a runner the default queue lacks, with the others that have it.
        let q = |name: &str, order: &[&str]| superci_core::plane::Queue { name: name.into(), order: order.iter().map(|w| w.to_string()).collect(), ..Default::default() };
        let placed = [q("standard", &["aws", "cloudflare"]), q("release", &["modal"])];
        let order = |x: superci_core::plane::Queue| x.order;
        assert_eq!(order(as_placed(q("standard", &[]), "standard", "standard", "standard", &placed)), ["aws", "cloudflare"]);
        assert_eq!(order(as_placed(q("base", &[]), "standard", "base", "standard", &placed)), ["aws", "cloudflare"]);
        assert_eq!(order(as_placed(q("release", &["cf"]), "release", "release", "standard", &placed)), ["cf"]);
        assert_eq!(order(as_placed(q("release", &["cf"]), "release", "standard", "standard", &placed)), ["cf"]);
        assert_eq!(order(as_placed(q("gone", &["cf"]), "gone", "gone", "gone", &placed)), ["cf"]);
        assert_eq!(["aws", "cloudflare", "modal"].map(|w| held_by(w, &placed, "standard")), ["aws (in no queue)", "cloudflare (in no queue)", "modal (in release)"]);
        assert_eq!(queue_to_join(queues.clone(), "standard", "standard"), Ok(None));
        assert_eq!(queue_to_join(queues.clone(), "standard", "nope").unwrap_err(), "nope is no queue of this CI: make it first (`superci queues create nope`).");
        let joins = queue_to_join(queues, "standard", "release").unwrap().unwrap();
        assert_eq!((joined(joins.clone(), "cloudflare").order, joined(joins, "aws").order), (vec!["aws".to_string(), "modal".into(), "cloudflare".into()], vec!["aws".to_string(), "modal".into()]));
        // A control plane that does not know queues: standard alone, as it runs every job: the order's runners (not
        // those taken out), the machine as its machine, the CI's largest machine, any run.
        let machine = superci_core::spec::Spec { cpu: Some(8), ..Default::default() };
        let (old, default) = crate::view::queues_in(&json!({ "routing": { "order": [{ "cloud": "aws" }, { "cloud": "modal", "off": true }, { "cloud": "cloudflare" }], "max_cpu": 16 } }), &machine);
        assert_eq!((old.len(), old[0].name.as_str(), old[0].machine.cpu, default.as_str()), (1, "standard", Some(8), "standard"));
        assert_eq!((old[0].order.clone(), old[0].max_cpu, old[0].allow.forks), (vec!["aws".to_string(), "cloudflare".into()], Some(16), true));
        let (bare, _) = crate::view::queues_in(&json!({}), &machine);
        assert_eq!((bare[0].order.len(), bare[0].allow.forks), (0, true));
        let (kept, default) = crate::view::queues_in(&json!({ "queues": [{ "name": "a" }, { "name": "b" }], "routing": { "default_queue": "b" } }), &machine);
        assert_eq!((kept.len(), default.as_str()), (2, "b"));
    }

    #[test]
    fn another_superci_that_takes_the_same_jobs_is_in_the_status_with_what_to_do() {
        let said = |beside: Value| status_lines(&json!({ "signed_in": "AWS", "control_plane": { "where": "AWS", "url": "https://a", "ready": true }, "status": { "jobs": [], "beside": beside } })).into_iter().filter(|l| l.starts_with("Two SuperCIs")).collect::<Vec<_>>();
        assert_eq!(said(json!({ "runners": "tryci-gm8muzk538gi", "label": "acmeci", "repo": "acme/app", "job_id": 7, "at_ms": 1 })), ["Two SuperCIs  Another SuperCI on your GitHub answers to the label acmeci too. Its machines, named tryci-gm8muzk538gi-…, took a job in acme/app. If you no longer use it, uninstall its GitHub App. If you do, give this one a label of its own; its name can stay. Add it with `superci labels create NAME`, name it in your workflows, then `superci labels delete acmeci --confirm`."]);
        assert!(said(Value::Null).is_empty());
    }

    #[test]
    fn a_control_plane_with_all_it_needs_that_does_not_answer_is_said_so() {
        let said = status_lines(&json!({ "signed_in": "AWS", "control_plane": { "where": "AWS", "url": "https://a", "ready": false, "repositories": true, "runners": true } }));
        assert!(said.contains(&"Jobs can run  not now: its control plane does not answer".to_string()), "{said:?}");
    }

    #[test]
    fn how_long_ago_and_tests_that_failed_as_expected_are_said_at_their_edges() {
        let now = 10_000_000_000u64;
        assert_eq!([ago(now, now - 59_999), ago(now, now - 60_000), ago(now, now - 3_599_999), ago(now, now - 3_600_000), ago(now, now - 2_879 * 60_000), ago(now, now - 2_880 * 60_000)],
            ["just now", "1 min ago", "59 min ago", "1 h ago", "47 h ago", "2 days ago"]);
        let with = |ran: usize| expected_lines(&serde_json::json!({ "failed_as_expected_tests": [{ "name": "flaky" }], "ran": vec![serde_json::json!({}); ran] }), "");
        assert!(!with(30).iter().any(|l| l.contains("Failed as expected")) && with(31).iter().any(|l| l.contains("Failed as expected")));
    }

    use super::*;

    #[test]
    fn an_account_named_goes_to_the_cis_own_aws_runners_only_when_its_control_plane_answered_it_has_none() {
        assert!(own_aws_first(Ok((true, false))).unwrap());
        assert!(!own_aws_first(Ok((true, true))).unwrap());
        for said in [Ok((false, false)), Ok((false, true)), Err(Fail::Failed("unread".into()))] {
            let Err(Fail::Failed(why)) = own_aws_first(said) else { panic!("not stopped") };
            assert!(why.contains("did not answer whether it has AWS runners yet") && why.contains("Nothing was made"), "{why}");
        }
    }

    #[test]
    fn a_logs_source_and_the_age_of_its_last_line_are_said() {
        let now = superci_core::aws::parse_iso_ms("2026-10-16T21:30:46Z").unwrap();
        let got = json!({ "source": "GitHub's, then what its machine sent after it", "last_line_at": "2026-10-16T21:18:46", "running": true });
        assert_eq!(log_said(&got, now), ["(The log is GitHub's, then what its machine sent after it; its last line 21:18:46 UTC, 12 minutes ago; the job is still running (a running job's log comes in blocks, minutes behind at times: `superci jobs retrieve` again for more).)"]);
        assert_eq!(log_said(&json!({ "source": "GitHub's", "last_line_at": "2026-10-16T21:30:16" }), now), ["(The log is GitHub's; its last line 21:30:16 UTC, 30 s ago.)"]);
        assert!(log_said(&json!({}), now).is_empty(), "an older control plane says no source");
    }

    #[test]
    fn each_slots_counts_and_each_test_that_failed_as_expected_are_said() {
        let mut log = String::new();
        for slot in 1..=2 { log.push_str(&format!("[slot {slot}] Running 40 tests using 2 workers\n")); for i in 0..40 { log.push_str(&format!("[slot {slot}]   {}  {} [c] › e2e/s{slot}.spec.ts:{}:1 › t{i} (1s)\n", if slot == 2 && i == 39 { '✘' } else { '✓' }, i + 1, i + 1)) } log.push_str(&format!("[slot {slot}]   {} passed (9s)\n", if slot == 2 { 39 } else { 40 })); if slot == 2 { log.push_str("[slot 2]   1 failed\n") } }
        let t = serde_json::to_value(crate::test_results::read(&log)).unwrap();
        assert_eq!(process_lines(&t, ""), ["  [slot 1] 0 failed, 40 passed", "  [slot 2] 1 failed, 39 passed, 1 failed as expected"]);
        let said = expected_lines(&t, "");
        assert_eq!(said[..2], ["Failed as expected:".to_string(), "  ✓ [c] t39  (e2e/s2.spec.ts:40:1)".to_string()], "named: the list of what ran is too long to show");
        assert!(said[2].contains("Playwright prints no error for these"));
        assert!(tests_lines(&t, "")[1].starts_with("  [slot 1]"), "each slot's counts right after the totals");
    }

    fn args(line: &str) -> Args { Args::parse(&line.split_whitespace().map(str::to_string).collect::<Vec<_>>()).unwrap() }

    /// A limit a month is dollars or `none`; what was spent is said against it.
    #[test]
    fn a_monthly_limit_is_dollars_or_none() {
        assert_eq!((dollars("200").unwrap(), dollars("12.5").unwrap(), dollars("none").unwrap()), ("200".to_string(), "12.5".to_string(), String::new()));
        for bad in ["0", "-5", "lots", "", "inf", "free"] { assert!(dollars(bad).is_err(), "{bad}") }
        assert_eq!(month_line("The CI", 14.224, Some(100.0)), "The CI spent $14.22 on machines this month, of $100 allowed.");
        assert_eq!(month_line("The AWS account", 0.0, None), "The AWS account spent $0.00 on machines this month; no limit is set.");
        assert_eq!(month_line("The CI", 2.0, Some(0.0)), "The CI spent $2.00 on machines this month, and is free only: its jobs go only where they cost nothing.");
    }

    #[test]
    fn a_name_that_is_none_of_the_control_planes_here_stops_the_command() {
        let (id, url, place) = ("aaaaaaaaaaaa", "https://a.lambda-url.us-east-1.on.aws", "AWS · 111111111111 · us-east-1");
        // Nothing named: as before.
        name_plane(&args("status"));
        assert!(named_is(id, url, place).is_ok());
        // Named by its id or by its address: the one in use passes, another stops with what was named and where.
        name_plane(&args("runners update aws --max-jobs=5 --plane=aaaaaaaaaaaa"));
        assert!(named_is(id, url, place).is_ok());
        name_plane(&args("status --plane=https://a.lambda-url.us-east-1.on.aws/"));
        assert!(named_is(id, url, place).is_ok());
        name_plane(&args("runners update aws --max-jobs=5 --plane=bbbbbbbbbbbb"));
        let Err(Fail::Failed(said)) = named_is(id, url, place) else { panic!("another control plane named") };
        assert_eq!(said, "--plane names the control plane bbbbbbbbbbbb, which is not among the control planes here (this would have acted on aaaaaaaaaaaa, AWS · 111111111111 · us-east-1). Nothing was done. `superci planes list` lists them.");
        name_plane(&args("status"));
    }

    #[test]
    fn words_and_flags() {
        let a = args("runners update aws --max-jobs 5 --monthly-usd=200 --networks a --networks b --confirm");
        assert_eq!(a.words, ["runners", "update", "aws"]);
        assert!(a.has("confirm") && !a.has("json") && a.get("max-jobs") == Some("5") && a.get("monthly-usd") == Some("200") && a.all("networks") == ["a", "b"]);
        let parse = |line: &str| Args::parse(&line.split_whitespace().map(str::to_string).collect::<Vec<_>>()).err();
        assert_eq!(parse("status --jsno").unwrap(), Fail::Usage("--jsno is not a flag of superci".into()));
        assert_eq!(parse("planes create aws --region").unwrap(), Fail::Usage("--region needs a value".into()));
        assert!(args("-h").has("help") && args("-V").has("version"));
        assert_eq!(truth(&args("runners update aws --enabled=false"), "enabled"), Ok(Some(false)));
        assert_eq!(truth(&args("runners update aws"), "enabled"), Ok(None));
        assert!(matches!(truth(&args("runners update aws --enabled off"), "enabled"), Err(Fail::Usage(e)) if e == "--enabled is true or false, not off."));
    }

    #[test]
    fn help_for_all_and_for_each() {
        let all = help("");
        // Every resource's commands are in the list of all, and each has help of its own.
        for (word, usage, _) in HELP {
            assert!(all.contains(usage), "{word} is in the list");
            let one = help(word);
            assert!(one.starts_with(usage) && one.contains("--json") && !one.contains("Runners:"), "{word} has its own help");
        }
        assert!(all.starts_with("SuperCI —") && all.contains("superci <resource> <operation> [id] [--param=value]") && all.contains("superci help RESOURCE") && all.contains("SUPERCI_HOME") && all.contains("--workspace=ID") && help("workspaces").contains("SUPERCI_WORKSPACE=ID"));
        assert!(help("runners").contains("aws-on-demand") && help("connections").contains("SUPERCI_GITLAB_TOKEN") && help("connections").contains("GitHub offers that nowhere else"));
        // A page's end: the command for the next, from a run's id or from where a page of runs stopped reading.
        let asked = (String::new(), superci_core::plane::PAGE.0, None);
        assert_eq!((page_end("runs", &asked, true, &serde_json::json!(158), false), page_end("runs", &asked, true, &serde_json::json!("1790000000000:42"), false)),
            (vec!["More: superci runs list --after=158".to_string()], vec!["More: superci runs list --after=1790000000000:42".to_string()]));
        // The lists a filter takes say its keys, each its own; others say none.
        assert!(help("jobs").contains("What --filter takes (jobs list):") && help("jobs").contains("its machine's type") && help("runs").contains("What --filter takes (runs list):")
            && !help("runs").contains("its machine's type") && !help("machines").contains("--filter takes"));
        // Every command `run` and `in_browser` know is in some resource's lines.
        for command in ["superci join URL", "superci people list", "superci people create", "superci people update ID", "superci people delete ID --confirm", "superci people approve CODE", "superci dashboard", "superci login", "superci logout", "superci status", "superci jobs list", "superci jobs retrieve ID", "superci runs list", "superci runs retrieve ID", "superci keys list", "superci keys create NAME", "superci keys delete NAME",
            "superci queues list", "superci queues retrieve NAME", "superci queues create NAME", "superci queues update NAME", "superci queues delete NAME --confirm", "superci runners list", "superci runners create", "superci runners update CLOUD", "superci runners order", "superci runners delete CLOUD", "superci labels list", "superci labels create NAME", "superci labels delete NAME", "superci labels ignore NAME", "superci machine retrieve", "superci machine update", "superci limits retrieve", "superci limits update",
            "superci planes list", "superci planes create", "superci planes update", "superci planes move ID", "superci planes allow", "superci planes delete ID", "superci leave --confirm", "superci connections list", "superci connections create github OWNER", 
            "superci deliveries list", "superci deliveries retrieve ID", "superci connections create gitlab", "superci connections delete github OWNER", "superci connections delete gitlab", "superci projects list", "superci projects update", "superci public_repos list", "superci public_repos create", "superci public_repos delete",
            "superci runner_images list", "superci runner_images create NAME", "superci runner_images update NAME", "superci runner_images delete NAME", "superci accounts list", "superci accounts retrieve aws", "superci deliveries list", "superci projects update PROJECT_ID",
            "superci workspaces list", "superci workspaces create NAME", "superci workspaces update ID --id=NEW", "superci workspaces delete ID --confirm", "superci workflows list", "superci workflows update", "superci repositories update"] {
            assert!(all.contains(command), "{command}");
        }
    }

    #[test]
    fn what_a_person_is_needed_for() {
        assert_eq!(needs(NOT_SIGNED_IN).as_deref(), Some("superci login"));
        assert_eq!(needs(&sign_in_ended("aws")).as_deref(), Some("superci login aws"));
        assert_eq!(needs("Sign in with AWS first.").as_deref(), Some("superci login aws"));
        assert_eq!(needs("Sign in with Cloudflare first").as_deref(), Some("superci login cloudflare"));
        assert_eq!(needs("the Cloudflare sign-in expired: sign in again").as_deref(), Some("superci login cloudflare"));
        assert_eq!(needs("Sign in with Modal first: Its runners come along with the move.").as_deref(), Some("superci login modal"));
        assert_eq!(needs("3 jobs are running on AWS: Remove it when they finish, or stop them as you remove it."), None);
    }

    /// With SuperCI signed in nowhere, every command says so and asks for the sign-in; one that deletes asks for
    /// --confirm before anything else; half a command is said to be half, and what is none, none.
    #[test]
    fn nothing_runs_unasked_or_signed_out() {
        let dir = std::env::temp_dir().join(format!("superci-commands-{}-{}", std::process::id(), superci_core::crypto::random_id(6)));
        std::env::set_var("SUPERCI_HOME", &dir);
        for name in ["SUPERCI_GITLAB_TOKEN", "SUPERCI_KEY", "SUPERCI_PLANE"] { std::env::remove_var(name) }
        let run = |line: &str| run(&args(line), &mut |_| {}).map(|d| d.said).unwrap_err();
        let signed_out = Fail::Failed(NOT_SIGNED_IN.into());
        for line in ["status", "jobs list", "jobs retrieve 7", "runs list", "runs retrieve 7", "deliveries list", "deliveries retrieve 7", "keys list", "keys create agent", "keys delete agent", "runners list", "labels list", "labels create acmeci", "labels ignore superci", "name retrieve", "name update AcmeCI", "connections list", "planes list", "public_repos list", "machine retrieve", "machine update --cpu=8",
            "queues list", "queues retrieve standard", "queues create release --branches=main", "queues update release --default", "runners order aws-on-demand --queue=release", "machine update --cpu=8 --queue=release", "planes update", "planes create modal", "planes create aws --region=us-east-1", "runners create aws", "runners order aws", "runners update aws --max-jobs=3", "limits retrieve", "limits update --max-cpu=8", "limits update --max-hours 12",
            "public_repos create acme/site", "public_repos delete acme/site", "projects list", "projects update 7 --enabled=true", "projects update --all --enabled=true", "planes allow", "planes move abcdef123456",
            "planes update --dry-run", "runners create cloudflare --dry-run", "runner_images list", "runner_images create rust-ci --reference=ghcr.io/acme/ci:1", "runner_images update rust-ci --reference=ghcr.io/acme/ci:2", "runner_images update rust-ci --modal-secret=", "runner_images delete rust-ci"] {
            assert_eq!(run(line), signed_out, "{line}");
        }
        for line in ["queues delete release", "planes delete abcdef123456", "leave", "runners delete aws", "labels delete superci", "connections delete github acme", "connections delete gitlab"] {
            assert!(matches!(run(line), Fail::Unconfirmed(e) if e.starts_with("This would ") && e.ends_with("Add --confirm to do it, or --dry-run to check it first.")), "{line}");
            assert_eq!(run(&format!("{line} --confirm")), signed_out, "{line}");
            assert_eq!(run(&format!("{line} --dry-run")), signed_out, "{line}: a dry run checks the sign-in too");
        }
        for (line, says) in [("runners create gcp", "Say which: `superci runners create aws`"), ("planes create", "Say where: `superci planes create aws"), ("planes create aws", "Say where: --region"), ("planes move", "Say where to:"), ("planes delete", "Say which:"),
            ("runners order", "Say the order:"), ("public_repos create", "Say which:"), ("runner_images create rust-ci", "Say which and where:"), ("runner_images create --reference=ghcr.io/acme/ci:1", "Say which and where:"), ("runner_images delete", "Say which:"), ("runner_images update rust-ci", "Say which and what:"), ("runner_images update --reference=ghcr.io/acme/ci:2", "Say which and what:"),
            ("runner_images update rust-ci --reference=https://ghcr.io/acme/ci", "Check the image's address:"), ("runner_images update rust-ci --modal-secret=a!secret", "Check the Modal Secret's name:"), ("connections create gitlab", "Give the GitLab token by name: SUPERCI_GITLAB_TOKEN"), ("connections create gitlab --token-env MY_TOKEN", "Give the GitLab token by name: MY_TOKEN"),
            ("jobs retrieve", "Say which: `superci jobs retrieve ID`"), ("runs retrieve", "Say which: `superci runs retrieve ID`"), ("jobs retrieve seven", "Say which: `superci jobs retrieve ID`"), ("keys create", "Give it a name:"), ("keys delete", "Say which:"), ("name update", "Say what to call it:"), ("labels ignore", "Say which: `superci labels ignore NAME`."), ("keys create agent --days soon", "--days is a number"),
            ("projects update 7", "Say which way:"), ("projects update --all --enabled=false", "Projects are switched off one at a time"),
            ("planes", "`superci planes` takes an operation."), ("limits", "`superci limits` takes an operation."), ("runners frob", "`frob` is not an operation of `superci runners`."), ("limits set", "`set` is not an operation of `superci limits`."),
            ("aws", "`aws` is not a command of superci."), ("accounts", "`superci accounts` takes an operation."), ("accounts frob", "`frob` is not an operation of `superci accounts`."), ("accounts retrieve", "Say which cloud's:"), ("accounts retrieve modal", "Say which cloud's:"),
            ("deliveries", "`superci deliveries` takes an operation."), ("projects frob", "`frob` is not an operation of `superci projects`."),
            ("connections create", "Say which: `superci connections create github OWNER`"), ("connections create bitbucket x", "Say which: `superci connections create github OWNER`"), ("connections delete", "Say which: `superci connections delete github OWNER --confirm`"), ("connections delete github", "Say which: `superci connections delete github OWNER --confirm`."),
            ("github list", "`github` is not a command of superci."), ("gitlab create", "`gitlab` is not a command of superci."), ("github_deliveries list", "`github_deliveries` is not a command of superci."), ("frobnicate", "`frobnicate` is not a command of superci.")] {
            assert!(matches!(run(line), Fail::Usage(e) if e.starts_with(says)), "{line}");
        }
        assert_eq!(super::run(&args("logout"), &mut |_| {}).unwrap().said, ["Nothing was kept on this machine."]);
        // A cloud is what an operation takes, never a command of its own.
        assert_eq!(super::run(&args("accounts list"), &mut |_| {}).unwrap().said, [NOT_SIGNED_IN]);
        assert_eq!(run("accounts retrieve aws"), Fail::Failed("Sign in with AWS first.".into()));
        assert_eq!(needs("Sign in with AWS first.").as_deref(), Some("superci login aws"));
        // What opens the browser asks for the same first.
        assert!(matches!(in_browser(&args("login gcp")), Some(Err(Fail::Usage(_)))) && matches!(in_browser(&args("connections create github")), Some(Err(Fail::Usage(_)))));
        assert_eq!(in_browser(&args("connections create github acme")).unwrap().unwrap_err(), signed_out);
        assert!(in_browser(&args("status")).is_none() && in_browser(&args("connections list")).is_none() && in_browser(&args("connections create gitlab")).is_none());
        // A key that only reads, given by name, is no sign-in: a change says so, and names what is needed.
        std::env::set_var("SUPERCI_PLANE", "https://plane.example");
        std::env::set_var("SUPERCI_KEY", "superci_read_x");
        assert_eq!(run("runners create aws"), Fail::Failed(ONLY_READS.into()));
        assert_eq!(needs(ONLY_READS).as_deref(), Some("superci login"));
        std::env::set_var("SUPERCI_PLANE", "plane.example");
        assert!(matches!(run("status"), Fail::Usage(e) if e.starts_with("SUPERCI_PLANE is the control plane's address")));
        for name in ["SUPERCI_KEY", "SUPERCI_PLANE"] { std::env::remove_var(name) }
        // Workspaces. None yet: the first one is there without being made, and another name is none.
        std::env::remove_var("SUPERCI_WORKSPACE");
        let ok = |line: &str| super::run(&args(line), &mut |_| {}).unwrap().said;
        assert_eq!(ok("workspaces list"), ["None yet: the first one (default) is made when you sign in (`superci login`)."]);
        assert_eq!(run("status --workspace=acme"), Fail::Failed("--workspace names the workspace acme, and none is called that on this machine (the only one is default). Nothing was done. `superci workspaces list` lists them.".into()));
        assert_eq!(run("status --workspace=default"), signed_out);
        // One: nothing needs naming.
        assert_eq!(ok("workspaces create Acme")[0], "The workspace Acme is made, with nothing in it yet. Its id is acme.");
        assert_eq!(run("status"), signed_out);
        assert_eq!(run("workspaces create acme"), Fail::Failed("There is a workspace with the id acme already. Give this one another name.".into()));
        // Two: a command says which, or stops and lists them. Nothing picks one.
        assert_eq!(ok("workspaces create Globex CI")[0], "The workspace Globex CI is made, with nothing in it yet. Its id is globex-ci.");
        ok("workspaces update globex-ci --id=globex");
        let which = Fail::Failed("2 workspaces are kept on this machine: acme, globex. Say which: --workspace=ID (or SUPERCI_WORKSPACE=ID). Nothing was done.".into());
        for line in ["status", "jobs list", "planes list", "runners update aws --max-jobs=3", "logout", "planes delete abcdef123456 --confirm", "name update AcmeCI"] { assert_eq!(run(line), which, "{line}") }
        assert_eq!(in_browser(&args("login aws")).unwrap().unwrap_err(), which);
        assert_eq!(in_browser(&args("connections create github acme")).unwrap().unwrap_err(), which);
        assert_eq!(run("status --workspace=globex"), signed_out);
        std::env::set_var("SUPERCI_WORKSPACE", "acme");
        assert_eq!(run("status"), signed_out);
        // What stops everything takes its workspace from the command itself, never from the terminal's variable.
        assert_eq!(run("leave --confirm"), Fail::Failed("2 workspaces are kept on this machine: acme, globex. Say which: --workspace=ID (on this command itself). Nothing was done.".into()));
        assert_eq!(run("leave --confirm --workspace=acme"), signed_out);
        // A name that is none of them stops the command: it never falls through to another.
        std::env::set_var("SUPERCI_WORKSPACE", "initech");
        assert_eq!(run("status"), Fail::Failed("SUPERCI_WORKSPACE names the workspace initech, and none is called that on this machine (here: acme, globex). Nothing was done. `superci workspaces list` lists them.".into()));
        assert_eq!(run("status --workspace=acme"), signed_out, "the flag comes before the variable");
        std::env::remove_var("SUPERCI_WORKSPACE");
        // The list, a new name, and forgetting one (which needs --confirm and a name that is one of them).
        assert_eq!(ok("workspaces list"), [format!("{:<24} Acme · nothing set up yet", "acme"), format!("{:<24} Globex CI · nothing set up yet", "globex")]);
        assert_eq!(ok("workspaces update globex --id=initech"), ["The workspace globex has the id initech now."]);
        assert_eq!(run("workspaces update acme --id=initech"), Fail::Failed("There is a workspace with the id initech already.".into()));
        assert!(matches!(run("workspaces delete initech"), Fail::Unconfirmed(e) if e.starts_with("This would sign the workspace initech out and forget it on this machine")));
        assert_eq!(run("workspaces delete nope --confirm"), Fail::Failed("There is no workspace with the id nope on this machine (`superci workspaces list`).".into()));
        assert_eq!(ok("workspaces delete initech --dry-run"), ["Would sign the workspace initech out and forget it on this machine; nothing in its clouds is deleted. Nothing was changed."]);
        assert_eq!(ok("workspaces delete initech --confirm"), ["The workspace initech is forgotten on this machine. Nothing in its clouds was deleted."]);
        assert_eq!(run("status"), signed_out, "one is left: nothing needs naming again");
        for (line, says) in [("workspaces", "`superci workspaces` takes an operation."), ("workspaces create", "Give it a name:"), ("workspaces create 9", "A name is 2 to 24 letters"), ("workspaces update acme", "Say its new id:"), ("workspaces delete", "Say which:"), ("workspaces frob", "`frob` is not an operation of `superci workspaces`.")] {
            assert!(matches!(run(line), Fail::Usage(e) | Fail::Failed(e) if e.starts_with(says)), "{line}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn whose_rule_a_refusal_is_said_for_each_kind_of_policy() {
        use superci_core::aws::{By, Refusal};
        let r = |by: By, policy: &str| refused_by(&Refusal { action: "ec2:RunInstances".into(), by, policy: policy.into() });
        assert_eq!(r(By::Organization, "arn:aws:organizations::222222222222:policy/o-1/service_control_policy/p-abc"), "your AWS organization's policy p-abc (management account 222222222222)");
        assert_eq!(r(By::Organization, ""), "your AWS organization's policy");
        assert_eq!(r(By::OrganizationResources, "arn:aws:organizations::222222222222:policy/o-1/resource_control_policy/p-rcp"), "your AWS organization's resource policy p-rcp");
        assert_eq!(r(By::Boundary, ""), "the permissions boundary of the role signed in as");
        assert_eq!(r(By::Identity, ""), "the permissions of the role signed in as");
        assert_eq!(r(By::Session, ""), "this sign-in's session policy");
        assert_eq!(r(By::Resource, ""), "the resource's own policy");
        assert_eq!(r(By::Unsaid, ""), "AWS, which did not say whose rule it is");
    }

    #[test]
    fn the_tests_that_ran_are_listed_with_each_outcome_and_none_or_too_many_are_not() {
        let t = json!({ "ran": [{ "name": "a", "outcome": "passed", "file": "a.spec.ts" }, { "name": "b", "outcome": "failed" }, { "name": "c", "outcome": "skipped" }, { "name": "d", "outcome": "flaky" },
            { "name": "e", "outcome": "failed as expected" }, { "name": "f", "outcome": "interrupted" }], "failed_as_expected_tests": [{ "name": "e" }] });
        assert_eq!(ran_lines(&t, ""), ["What ran:", "  ✓ a  (a.spec.ts)", "  ✗ b", "  – c", "  ✓ (flaky) d", "  ✓ (failed as expected) e", "  · f"]);
        assert!(ran_lines(&json!({ "ran": [] }), "").is_empty() && ran_lines(&json!({}), "").is_empty());
        assert!(ran_lines(&json!({ "ran": vec![json!({ "name": "x" }); 31] }), "").is_empty(), "too many to read: the counts say it");
        // Failed as expected, among few that ran: not named again, only what it means.
        let said = expected_lines(&t, "");
        assert!(said.len() == 1 && said[0].starts_with("(Marked to fail"), "{said:?}");
        assert!(expected_lines(&json!({}), "").is_empty());
        // A log that could not be read, and one with no runner's results in it.
        assert_eq!(tests_lines(&json!({ "error": "gone" }), "  "), ["  Its log could not be read: gone"]);
        let none = tests_lines(&json!({ "runners": [], "notes": ["a note"], "note": "the job failed", "artifacts": [{ "name": "report", "fetch": "superci artifacts retrieve report --run=1" }], "artifacts_at": "https://github.com/acme/app/actions/runs/1#artifacts" }), "");
        assert_eq!(none, ["No test results in its log (none of Vitest, Jest, Playwright, pytest, cargo or Go said any).", "a note", "the job failed", "Artifact report: `superci artifacts retrieve report --run=1`", "Its artifacts: https://github.com/acme/app/actions/runs/1#artifacts"]);
        // Each process's counts, with what each had beside passing and failing.
        assert_eq!(process_lines(&json!({ "by_process": [{ "mark": "[slot 1]", "failed": 0, "passed": 2, "skipped": 1, "flaky": 1 }] }), ""), ["  [slot 1] 0 failed, 2 passed, 1 skipped, 1 flaky"]);
        assert_eq!(totals_line(&json!({ "failed": 1, "passed": 3, "skipped": 2, "flaky": 1, "failed_as_expected": 1, "runners": ["playwright"] })), "Tests: 1 failed, 3 passed, 2 skipped (playwright), of the passed 1 failed as expected, 1 flaky");
    }

    #[test]
    fn nothing_typed_is_no_words_and_no_flags() {
        let a = Args::parse(&[]).unwrap();
        assert!(a.words.is_empty() && !a.has("json") && a.word(0).is_empty());
        assert_eq!(truth(&args("projects update 1 --enabled=true"), "enabled"), Ok(Some(true)));
    }

    #[test]
    fn a_dry_run_says_what_it_would_do() {
        let a = args("connections create gitlab --dry-run");
        let fields = [field("url", "https://gitlab.com"), field("token", "glpat-secret")];
        let done = dry(&a, "connect https://gitlab.com with the token in SUPERCI_GITLAB_TOKEN", "/gitlab/connect", &fields).unwrap();
        assert_eq!(done.said, ["Would connect https://gitlab.com with the token in SUPERCI_GITLAB_TOKEN. Nothing was changed."]);
        assert!(done.data["dry_run"] == true && done.data["form"]["to"] == "/gitlab/connect" && done.data["form"]["fields"]["token"] == "(given)" && !done.data.to_string().contains("glpat-secret"));
        assert!(dry(&args("connections create gitlab"), "x", "/gitlab/connect", &fields).is_none());
    }
}
