# Security

## Reporting a problem

Please report security problems privately, through GitHub's **Report a vulnerability** button on this repository's
Security tab, not in a public issue. Say what you found, how to reproduce it, and what it lets someone do. You will get
an answer within three working days, and a fix or a plan within two weeks. We credit reporters who want it.

Supported: the latest release. Control planes are updated from the dashboard (Control plane → Update).

## How SuperCI is built, and where the trust lines are

- **The dashboard** runs on your computer (`localhost:8976`). It opens with a random key in its URL, which becomes a
  cookie. It answers only on this computer's own address, and makes changes only on requests from its own pages.
- **SuperCI's sign-ins** are its own, kept on your computer by workspace, in `~/.superci/workspaces/ID/sign-ins.json` (readable by you alone; a workspace reads no other's), so
  the dashboard opens signed in and commands such as `superci status` run without a browser. It reads no other
  tool's credentials: no AWS profile, no wrangler or Modal login, none of their environment variables. What is kept:
  - AWS: the browser sign-in. It can do what you can in that account, and AWS ends it after twelve hours at most.
  - Cloudflare: the browser sign-in, renewed by SuperCI until you end it. It reaches Workers and containers in the
    accounts you can reach; Cloudflare has nothing narrower.
  - Modal: a token for your workspace, until you delete it in Modal.
  - A key to read your control plane's status, renewed every thirty days.
  Anyone who can read that file can act as SuperCI does in those clouds. `superci logout` removes it, asks Cloudflare
  to end its sign-in, and asks your control plane to forget the key. Nothing of this is in your control plane or
  anywhere outside your computer.
- **A team's dashboard** (`superci server --url=…`) runs on a server of yours, for people in browsers elsewhere.
  - It listens on that server alone (`127.0.0.1`) unless `--listen` says otherwise, behind a proxy of yours with HTTPS.
    It answers only for the host in its URL, makes changes only on requests from its own pages, and shows nothing to
    whoever is not signed in.
  - It is set up from a link it prints: random, good for an hour, for one browser, and over once there is an Admin.
  - People sign in with GitHub (through an App of your organization's that reads its members and nothing else), GitLab or
    Gitea (an application you make there), or Tailscale. Tailscale's word is taken only at a `.ts.net` address, on a server
    that listens on `127.0.0.1`: its proxy is then the only way in from elsewhere, and leaves out what others claim.
  - A sign-in lasts thirty days, in a cookie no script reads. The server keeps its SHA-256. It is over at once for
    somebody an Admin removes, and within the hour for whoever leaves the organization, with their keys. Somebody blocked
    or deleted at GitLab, or kept from signing in at Gitea, is signed out within the hour too, and their keys end a day
    later.
  - The control plane checks what somebody may do again, by their role as it keeps it.
  - The server holds the workspace's sign-ins to clouds, as your computer would: whoever can read its files, or run
    programs as its user, can act as SuperCI does there. Give it a computer or a container of its own.
- **People's keys**: each is one person's, never does more than they may, lasts 90 days at most for a computer that
  joined (`superci join`) and a year for a read or run key, and ends with them. The control plane keeps their SHA-256.
- **The control plane** runs in your cloud account (a Cloudflare Worker, an AWS Lambda, or a Modal app), or on a server
  of yours (`ghcr.io/supercorp-ai/superci-control-plane`). It is open
  to the internet, because GitHub, GitLab and Gitea send it webhooks. Anything else needs one of these:
  - a GitHub or Gitea signature (HMAC, compared in constant time);
  - the GitLab webhook secret;
  - a dashboard key (random, expiring, kept in the control plane's own secrets);
  - a key that only reads (`superci keys create`): it sees what the dashboard sees and a job's log, and changes
    nothing. The control plane keeps its SHA-256, not the key, and it expires;
  - a one-time move token.
  A job's log is fetched by the control plane when a key holder asks, with your GitHub App's token for that job's
  repository (or your GitLab token), and passed on. GitHub masks secrets in logs; what a job printed is otherwise
  what a key holder reads.
  It signs short-lived tokens (ES256), but only for its own runner agents, for AWS, and for the jobs of runs from a
  computer (what they may read and write in the cache, as GitHub's token says it for its jobs). It never signs
  claims a caller picks.
- **A control plane on a server of yours** is a program of its own: no dashboard, nobody's sign-in to a cloud, and no
  access to Docker or to the server.
  - Its first start prints a code that lets one computer in: random, good once and for an hour. Another is made only by a
    command on the server. Each computer then has a key of its own, for 90 days at most and renewed while it is used.
  - Other people sign in to it with GitHub (through an App that reads no code), GitLab or Gitea, with PKCE. It learns who
    they are, and keeps nothing it was let in with there. Only somebody an Admin added comes in. Their computer then has a
    key of its own, for 90 days: it does what their role does at that moment, and ends when they are removed. It does not
    ask GitHub, GitLab or Gitea about them again before that, so an Admin removes whoever leaves.
  - It takes a newer version only when an Admin asks for it: from SuperCI's releases, with SuperCI's signature on it
    (checked again at each start), and never an older one. With `SUPERCI_UPDATES=image` only its image updates it.
  - Settings and secrets are written to it over HTTPS with such a key. It says which there are, and never what they are.
  - Its secrets, and the records that hold any, are sealed (XChaCha20-Poly1305) with a key kept in a file apart from its
    database: in the same folder unless you name another place (`SUPERCI_ENCRYPTION_KEY_FILE`, a Docker secret for one).
    A copy of its database alone gives none of them away; whoever can read both, or run programs as its user, has them.
  - A CI moves away from it only with a token made by a command on the server: a computer's key alone cannot take it.
  - Its image runs as an ordinary user with no rights of Linux's, and the Compose file lets it write to its volume alone.
- **Runner agents** (Cloudflare, Modal) accept only tokens signed by the one control plane they were set up for. The
  token must be for the agent's own address and must not have expired.
- **Machines** run one job each and end when it ends. A machine also has its own time limit: six hours unless you
  set another (Settings → Limits → Longest job; up to five days on AWS, a day on Modal, six hours on Cloudflare),
  enforced by
  the machine itself (AWS: a timer plus a scheduled shutdown, and the machine terminates on power-off) or by the cloud
  (Cloudflare: the runner's alarm; Modal: the sandbox timeout). This works even if the control plane is gone. The
  control plane also sweeps up machines whose job never came (after 10 minutes) and machines past the limit.

- **The cache** is kept in a bucket of the control plane's in each region its AWS machines run in
  (`superci-plane-<id>-<region>`), in your account; a machine reaches it through an S3 endpoint in the control
  plane's network, so it does not cross the internet. Nothing of it reaches SuperCI. On each machine `superci-cache`
  serves GitHub's cache protocol to the job's actions; it holds no AWS keys. For every lookup and save it sends the
  control plane the job's own token, with a link only that machine has (it works until the machine's longest job
  would be over). The control plane checks the token's signature against GitHub's published keys (or its own, for a
  run from a computer), and answers with links to the bucket that each do one thing for an hour: read one piece of
  one entry, or write one piece of the entry being saved. What a token lets a job read and write is what GitHub put
  in it: its repository's entries, in the scopes GitHub lists (a pull request writes only its own). A job can't read
  another repository's cache, or write another branch's. A job runs as root on its machine, so it can use its own
  token as `superci-cache` does: that gives it what GitHub's cache would give it, and nothing more.
  Turbo, Nx, Bazel and GitLab's runner reach `superci-cache` with no token of GitHub's; for them the control plane
  goes by the job it knows is on that machine (from GitHub's or GitLab's own events about it): its repository's
  entries, its branch's to write and the default branch's to read. A GitLab machine may write nothing until GitLab
  has said which job its runner took.
  The control plane's role may read, write and remove objects in its own buckets only, and makes no bucket; the
  dashboard makes each bucket (private, as AWS makes every new one) with your sign-in and removes it, with all it
  holds, when the control plane is deleted.

## Defaults that limit what a job can do

- **AWS machines** start in a network of the control plane's own in each region (a VPC tagged `superci-plane`),
  in a security group with no inbound rules. Nothing can reach a job's machine, jobs can't reach each other, and they
  can't reach your other machines' private addresses. The dashboard makes the network with your AWS sign-in (the
  control plane's role cannot make networks) and removes it with the control plane. Until it is made (Control plane →
  Permissions → Review), machines start in the region's default network.
  A region can be given a network of your own instead (Runners → AWS → Your own network): machines there start in
  your subnets with your security groups, and reach whatever that network reaches. What a job may reach is then
  yours to set, in those security groups. A network that cannot be found stops jobs there; they do not fall back
  to another network.

- **Public repositories:** their jobs are refused unless the repository is allowed in the dashboard (Settings →
  Limits). Even then, runs from a fork's pull request and `pull_request_target` runs are refused. On organizations,
  GitHub's default runner group also keeps runners away from public repositories.
- **Machine size:** a label asking for more than 32 CPUs (or 8 GB of memory per allowed CPU) is refused. The limit
  can be changed in the dashboard.
- **Jobs at once:** as many as the AWS account or Modal workspace allows, and 20 on Cloudflare, unless set otherwise. Monthly budgets per provider count estimated spend,
  including the time a runner waits for its job. AWS's on-demand machines are a provider of their own in the order,
  with their own limits.
- **Limits for a month and for a day**, for everything and for the AWS account (its spot and on-demand machines
  together), are checked before each job's machine starts, on the same estimate. Jobs already running finish.
- **A budget in the AWS account itself** (off unless you turn it on) is made with your own sign-in; the control
  plane gets no permission for it. AWS counts the account's real bill, all of it and hours late, and emails at 80%
  and at 100% of the monthly limit. Asked to, at 100% AWS also puts a rule on the control plane's role that refuses
  every new machine but one small kind (`t3a.small`, `t3.small`: the runner that fails a refused job on GitHub with
  the reason; no job's own machine is that kind), and takes it off when the next month begins. For that, a role is
  made that only AWS Budgets can use, for that one budget, to put that one rule on that one role.

## Known limits

These are tracked and will change. Until then, keep them in mind:

- **GitLab** has no runner for exactly one job, as GitHub does. Each job gets a project runner of its own, paused as
  soon as it takes a job and removed when the job ends. A job that reads its runner's token can't take another job
  with it. GitLab runs a fork's merge-request pipelines in the fork's project, so those never reach your runners.
- **Credentials** given to a control plane are broad:
  - the GitHub App on a personal account needs `administration: write`;
  - a GitLab token has the `api` scope.
  Prefer an organization install, and a project or group access token for GitLab.
- **Spot machines** can be taken back by AWS mid-job. The job fails and is run again once its run has finished
  (GitHub cannot restart one job of a run that is still going), at the next provider in your order below AWS's spot
  machines: AWS on-demand, unless you moved it or turned it off. With no other provider that can run it, it runs on a
  spot machine again. A job that must not run twice (a deploy) should say `spot=false` in its label. The machine says
  it was taken back with a link only it has, and a job runs as root on its machine, so a job can claim its own machine
  was taken back: it is then run once more, and two such claims in a quarter of an hour send new jobs past AWS's spot
  machines for half an hour. Nothing else follows from the link.
- **No spot machine, or a provider that cannot start a machine:** the job goes to the next provider in your order
  that can run it. By default that is AWS on-demand, at AWS's list price; each provider's monthly budget and jobs at
  once still apply. A job that lands on another provider runs in that provider's environment: from Cloudflare or
  Modal it does not reach a network of your own on AWS. To keep a job on one provider, name it in its label
  (`superci/provider=aws`).
- **GitHub Enterprise Server:** the control plane runs in your cloud account, not inside your network. Your server
  has to accept the control plane's API calls and be able to send it job events, and runners have to reach your
  server. A server that only your network can reach will not work with a control plane on Cloudflare or Modal.
- **GitHub's full image on Cloudflare** (experimental) comes from an address you set. With an address that ends
  in its index's checksum (as `image-reader pack` names what it makes), everything read is what was published: the
  index is checked against the address, each piece and the reader program against the index. With any other
  address, the image is whatever that address serves over https at the time. Jobs run inside the image as on
  GitHub's machines; whoever can publish at the address decides what runs in them.
- **Costs:** a running job's cost is estimated from list prices. When it ends, it is settled at the prices AWS billed
  for it, or as Cloudflare metered it (read while the dashboard is signed in to Cloudflare). Modal's are its sandbox
  price for the exact size. None of this subtracts free allowances or credits on your accounts.
