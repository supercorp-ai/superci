# Changelog

What changed in each version of SuperCI. The dashboard shows the entries your control plane does not have yet.

## 0.36.0 — 2027-01-02

The control plane runs on your own server; Gitea, Gaara and Promigence are supported

- **A control plane on your own server** ([#333](https://github.com/supercorp-ai/superci/issues/333)): a program and an image of its own, `ghcr.io/supercorp-ai/superci-control-plane`, with [a Compose file](https://github.com/supercorp-ai/superci/blob/main/control-plane/compose.yaml) that puts it up with its certificate. Its log gives the command that connects your computer. It keeps everything in one file on that server, its secrets sealed, and makes a copy each day. "My own server" is one more choice where a control plane is set up, and a CI moves to it or away from it with its settings, history and secrets.
- **People sign in to it with GitHub, GitLab or Gitea**, in place of a code for every computer. Set it up under Settings, Access, or with `superci sign_ins create`; add people with a role, and they run `superci join ADDRESS`. The first computer comes in with the code in the log, and a code works wherever signing in does not. A computer let in with a code stays connected as long as it opens SuperCI once in two months.
- **It updates from the dashboard**: press Update, or run `superci planes update`. It takes the new version from the release, checks SuperCI's signature, and tries it. If the new version does not start, the one before goes on with everything it had, and the dashboard says why. `docker compose pull && docker compose up -d` does it too. With `SUPERCI_VERSION` set, it stays on that version.
- **Gitea Actions, a first part.** Jobs of your own Gitea (1.26.2 or newer) whose `runs-on` is your SuperCI label run on your computers and your AWS machines: `superci connections create gitea --url=https://git.acme.dev`, then `superci repositories update OWNER/NAME --enabled=true`. Each job gets a runner of its own, which Gitea deletes after it. The token that registers runners stays in your control plane, and a job that your queue's rules refuse does not run. For now: Linux jobs in Docker, one repository at a time. In the dashboard: Repositories, then Connect Gitea. Forgejo is not supported yet, and connecting one says so, thanks to [@dusansimic](https://github.com/dusansimic) in [#357](https://github.com/supercorp-ai/superci/pull/357). Asked for by [@zjc17](https://github.com/zjc17) in [#343](https://github.com/supercorp-ai/superci/issues/343).
- **Your team signs in to its dashboard with Gitea too** (1.26.2 or newer), as with GitHub and GitLab.
- **Gaara's sandboxes are one more provider**: a fresh x64 Linux sandbox of 2, 4 or 8 CPUs for every job, in your Gaara account, 2 CPUs at $0.009 an hour, billed for the exact time. They take jobs of any repository and need no GitHub App of Gaara's and no route job: `superci runners create gaara-sandboxes`, or Connect on the Providers page, with an API key. Connecting keeps a snapshot there with the runner in it, so a job starts in about two seconds, and as many run at once as your plan allows. No Docker: a job with services or a container fails there.
- **Gaara's CI is a row of its own**: x64 Linux of 2, 4 and 8 CPUs, billed by the second, at the price of its sandboxes and from the same plan's balance. It needs one of its paid plans, and takes jobs of private repositories only: none from forks, and none that use Docker, services or a container. Its 8 CPUs, which its smallest plan does not have, are for jobs that say `runs-on: gaara-8v` themselves.
- **Promigence is one more provider**: x64 Linux of 2, 4 and 8 CPUs, billed by the second, with $10 of free credit, once, and no card asked for. Signing up there is by invitation for now, and its machines have an image of their own, not GitHub's. Like Blacksmith, it takes jobs through a route job.
- **A machine at AWS that is gone before its job began is replaced after two minutes.** SuperCI waited eight. It asks AWS once the machine had time to start, and the job's page says what became of each machine before the one it ran on, in AWS's words. Asked for by [@ilterugur](https://github.com/ilterugur) in [#347](https://github.com/supercorp-ai/superci/issues/347).
- **After an outage, every job you missed starts.** When GitHub cannot reach your control plane (a server switched off for the night, a tunnel that ended), SuperCI asked it again for the events of the last half hour only, once each. It found most older jobs another way, but one of a new repository, or a later job of a run already under way, could wait for good. Now it asks for everything it missed, as far back as GitHub keeps it (three days), and again for what fails once more.
- **A removed label can be ignored.** When another workspace or other runners take over a label you removed, jobs that wait long for it were still shown as waiting for you. The notice now has a second button, "Ignore", and `superci labels ignore NAME` does the same. Adding the label back and removing it again undoes it.
- **The warning that two SuperCIs take the same jobs says both ways to end it**: uninstall the other one's GitHub App if you no longer use it, with a link to your installed Apps and this one's name, which stays; or give this one a label of its own. It said only the second. From [#346](https://github.com/supercorp-ai/superci/issues/346).
- **A job that waits for a computer which runs others says so**: "MacBook Pro is busy with 2 jobs (0 CPUs left for jobs, 2 needed)". It said that the computer was "short of CPUs", as if it lacked something. From [#346](https://github.com/supercorp-ai/superci/issues/346).
- **The apps say in plain words what jobs can use.** On Resources, in SuperCI for Mac, Linux and Windows, the limits for all running jobs come first, and then how many jobs of a private and of a public GitHub repository fit at once. In the Mac app, a kind that does not fit says why, with a link that makes room for it. Asked for by [@assaf](https://github.com/assaf) in [#339](https://github.com/supercorp-ai/superci/issues/339).
- The empty field for a new label showed "acmeci", which read as the one to take. It now shows an example made from your workspace's name. From [#346](https://github.com/supercorp-ai/superci/issues/346).
- **SuperCI for Mac's window comes to the front when you ask for it.** With another app in front, it opened behind that app, at its start and from "Settings" in its menu, until you went to it with Command-Tab. Found by [@assaf](https://github.com/assaf) in [#337](https://github.com/supercorp-ai/superci/issues/337).
- Fixed: an event that GitHub sent hours late, or that someone had it send again on its page, started a machine even when its job was over by then. SuperCI now asks GitHub first.
- Fixed: SuperCI for Mac read its "Recent jobs" only when its window opened. In a window left open, jobs that ended since did not show. Found by [@assaf](https://github.com/assaf) in [#346](https://github.com/supercorp-ai/superci/issues/346).
- Fixed: on macOS 26, SuperCI for Mac's menu hung well below the menu bar. And with its icon kept by a menu bar manager, it opened where the icon used to be; it now opens where you press it. Also from [#337](https://github.com/supercorp-ai/superci/issues/337).
- Fixed: a label that was added and removed again within five minutes was not remembered, so jobs that waited for it were not shown.
- Fixed: where a provider runs a size only for its own label (a larger plan's, or one in beta), the route job said that it has no machine for it. It now says which `runs-on` gets it.
- Fixed: `superci accounts list` and `superci status` did not say that an AWS sign-in had ended.
- Fixed: while GitHub did not answer, the dashboard asked you to install the GitHub App again, and `superci connections list` said that it was not installed yet. They now say that GitHub did not answer.
- Fixed: leaving SuperCI, moving to another control plane or switching all GitLab projects off passed over a project whose webhooks GitLab did not answer about, and its webhook stayed behind. SuperCI now asks once more, then stops and names the project. The list of projects says which ones GitLab did not answer about.
- Fixed: on a phone, the window of a queue with a route job was wider than the screen, a long workflow name cut off its run's number, the steps of "Change label" were squeezed into a thin column, and so was what is said of a provider's key and free credit.
- Fixed: `superci server` checks each hour who is still in your GitLab group. At somebody blocked or deleted at GitLab the check broke off, and began again ten minutes later, once for each of them. They are now signed out in the same check, and everybody else is checked.
- Fixed: if your organization at GitHub or your group at GitLab was renamed just while `superci server` checked who is still in it, people could be signed out and their keys ended.

Thanks to [@philzx](https://github.com/philzx), who asked for a control plane on a server and worked out what it needed; to [@dusansimic](https://github.com/dusansimic), whose fix is in this release; to [@ilterugur](https://github.com/ilterugur), who measured how long a dead machine was waited for; to [@zjc17](https://github.com/zjc17), who asked for Gitea; and to [@assaf](https://github.com/assaf), whose reports are behind seven of these.

## 0.35.0 — 2027-01-01

Jobs stuck on a removed label are shown, and AWS machines no longer power off at start

- **A job that names a label you removed is shown, and one button starts it.** With a label removed in Settings while a workflow still named it, GitHub held that workflow's jobs for a runner that never comes, and the dashboard said that nothing waited. Now every page, `superci status`, `superci jobs list` and `superci runs list` say which repository's jobs wait and for which label. "Add it back" starts the jobs already waiting: nobody has to cancel and re-run them. GitLab's jobs too, and route jobs. Found by [@assaf](https://github.com/assaf) in [#346](https://github.com/supercorp-ai/superci/issues/346).
- **Removing a label says first which jobs still use it.** Remove took it away at a click. If recent jobs named it, you now see how many and in which repositories, and choose. `superci labels delete` says it too.
- "Edit runners" over a queue's runners only ever added one, so it is called "Add a runner". A runner already there is changed from the gear in its row. Also from [#346](https://github.com/supercorp-ai/superci/issues/346).
- **Pair a computer with the address you have open.** The apps asked for a "control plane address" and took only the exact one, so the address of a workspace's page on SuperCI Cloud was refused with "sign in first". Now any page of your workspace there works, with or without `https://`, and the apps say where the address is. A dashboard on your own computer, or your team's, says where to find the right one. Also in `superci-host join` and `serve`. Found by [@assaf](https://github.com/assaf) in [#344](https://github.com/supercorp-ai/superci/issues/344).
- **Two SuperCIs with the same label are told apart, and the label is changed on one page.** The warning read as if their names clashed. It now says that the label is what they share, and names the other workspace if it is one of yours. "Change label" opens three steps: add a label of its own, name it in your workflows, remove the old one. Found by [@assaf](https://github.com/assaf) in [#345](https://github.com/supercorp-ai/superci/issues/345).
- **Machines at AWS no longer power off seconds after they start.** Each one plans its own shutdown, so that it never outlives its job. On Ubuntu 26, SuperCI sometimes asked for that a moment before Ubuntu could plan anything, and Ubuntu then shut the machine down at once. The job waited 8 minutes for another one. With a 30 GB disk it happened nearly every time. Found by [@ilterugur](https://github.com/ilterugur) in [#347](https://github.com/supercorp-ai/superci/issues/347).
- Fixed: a job at AWS, on your own computer or in a Mac's VM that ended every `sleep` (`sudo pkill sleep`) ended its machine with them.
- Fixed: with several workspaces on a computer, the button on a page that asks first ("Set it anyway") did nothing but ask which workspace, and its links opened the first one.
- Fixed: SuperCI for Mac's menu could open off the screen once you had clicked the desktop while it was open, until the next click there. macOS moves every window aside at that click, and on a busy Mac it took the menu along.
- Setting up `superci server` goes on for as long as you are at it. It ended an hour after the link was opened, and then said "You are signed out" with a button that led nowhere. Now it ends after an hour without use, and says how to get another link.
- While a control plane does not answer, commands say so and fail. `superci jobs list` said "No jobs yet", `superci limits retrieve` said $0.00 and `superci keys list` said there were no keys, as if they had been told so. In `superci jobs retrieve --json`, estimates that could not be read are `null`, where they were an empty list.

Thanks to [@assaf](https://github.com/assaf), who wrote down each place where the labels and the address led them astray, and to [@ilterugur](https://github.com/ilterugur), who found the line that powered the machines off and proved it on real ones.

## 0.34.0 — 2027-01-01

Your computers say why no job comes, with a button that fixes it, and Windows PCs can join

- **Your computers say why no job comes, and one button fixes it.** SuperCI for Mac, Windows and Linux said "Ready for jobs" even when none could come. Now it says what is missing right after pairing and on its first page: a workspace that is not connected to GitHub yet, computers that are not in the order, or jobs that ask for another processor. It also says when another provider goes first. Found by Assaf Arkin ([@assaf](https://github.com/assaf)) in [#336](https://github.com/supercorp-ai/superci/issues/336).
- **You see which jobs skip your Mac before they run.** `runs-on: superci` asks for an x64 machine, and a Mac runs arm64 ones, so such jobs went elsewhere with nothing said. Routing, Overview, a job's page, `superci hosts list` and the app say so now. "Fix this" opens a page with the ways to change it: run x64 jobs on the Mac too, let `superci` ask for arm64, or leave it as it is.
- **A computer that gives a job too little says so as well.** A job that names no size asks for GitHub's: 2 CPUs and 8 GB of memory in a private repository, 4 and 16 GB in a public one. A computer set to give each job less was passed over with nothing said: an 8 GB Mac by every such job, a 16 GB one by those of public repositories. The same places say it now, with the same two ways out: give each job more there, or let `superci` ask for less.
- **A job that only your Mac could run waits and says what for.** With a Mac alone, a job that asked for x64 failed at once. Now it waits, says that the Mac has to run x64 jobs first, and starts by itself once it does, also while the Mac is still making its x64 image.
- **A Windows PC can be added as one of your computers.** Every control plane turned it away since 0.27.0, with "Say the computer's name, os (macos or linux)…". Update the control plane, then join it again: the PC's own program needs no update. The dashboard also names it Windows, where it would have said Linux.
- **The disk numbers say what they are.** The apps showed seven sizes without saying which one a job needs. Now each has its own words: the image all jobs start from, kept once; a job's own disk, made when it starts and deleted when it ends; and the most all of those may take together, of which nothing is set aside. Resources says how many jobs of a private and of a public repository fit at once, and what keeps more out. Images & cache lists what SuperCI takes on your disk now. Asked for by [@assaf](https://github.com/assaf) in [#339](https://github.com/supercorp-ai/superci/issues/339).
- **About 11 GB of your disk comes back**, 18 more where x64 jobs run: what an image is made of is deleted once it is made. And when you turn macOS or x64 jobs off, their image can go too: "Delete it" in SuperCI for Mac, or `superci-host images delete --of=macos` and `--of=x64`. The macOS one takes about 60 GB, the x64 one about 55.
- **SuperCI for Mac always opens.** With its menu bar icon hidden, by macOS or a menu bar manager, its menu opened off the screen and opening the app again showed nothing. The menu now opens under the menu bar, and opening the app always shows its window. Found by [@assaf](https://github.com/assaf) in [#337](https://github.com/supercorp-ai/superci/issues/337).
- **SuperCI for Windows always opens too**, in front and wholly on the screen. Its icon comes back after Explorer starts again, and Quit works while a question is open. "Open in SuperCI" in the dashboard opens it on Windows, which it never did.
- **On Windows, what you save takes effect at once**, and Quit stops everything the app started. The host program went on with its old settings, and could keep taking jobs after Quit. If the host program ends by itself, Windows starts it again within a minute. SuperCI's folder may be on another disk now (`SUPERCI_HOME`).
- **Uninstalling SuperCI for Windows takes it away whole.** It went on running with its files in place, and up to 50 GB of images stayed with nothing said. Now it is closed first, Windows stops offering it for links into SuperCI, and the uninstaller asks whether to delete the images and caches too. For a computer in several workspaces, `superci-host delete --all --confirm` does the same.
- **A Windows or Linux computer with 16 or 32 GB takes jobs of GitHub's size from the start.** The app gave each job half its memory, rounded down: 7 GB on a 16 GB computer, where a private repository's job asks for 8, so none ever came. Resources there also counts jobs at all the memory they take. It promised twice as many as fit.
- On Windows and Linux, a pairing that fails says why and can be tried again. The window went on saying "Waiting for approval".
- **Move your jobs shows what would change before anything does.** Overview's last step and Workflows open it. Pick a repository and see each job GitHub ran there last, what it asks for now, and whether it moves to SuperCI or stays, with why. One button copies a prompt that names those jobs for your coding agent, which opens a pull request. SuperCI needs no new GitHub permission for this and never reads your files. If you plan to add GitHub's runners, Blacksmith or similar later, say so there (or `superci workflows update --route-job`): the workflows get a route job from the start, and need no second change.
- **`superci workflows update` writes the route job.** With a provider such as Blacksmith, BuildPulse or GitHub in the order, it used to write a plain `runs-on` line, which those providers cannot take. It now adds the route job, points each job at it, and keeps existing `needs` and matrices. Check YAML suggests the same. A job that no provider in your order can run, such as a Mac job without a Mac, is left where it is, with why. So is one for another processor or a larger machine of GitHub's (`windows-11-arm`, `macos-15-intel`), which used to become a plain Windows or Mac job.
- **Signing in to a team's `superci server` waits while GitHub or GitLab is busy**, and goes on by itself. When either answered "too many requests", the person was turned away.
- Overview's first step leads straight to connecting GitHub or GitLab.
- Sengi gets jobs in organizations that have its older GitHub App too. SuperCI looked for the newer one alone, and sent those jobs elsewhere. By Jackson Cantrell ([@CantrellJax](https://github.com/CantrellJax)) of Sengi in [#338](https://github.com/supercorp-ai/superci/pull/338).
- Coreload gives $2 of free credit now, once, for jobs of up to 10 minutes. It was $6, for jobs of up to 30.

Thanks to [@assaf](https://github.com/assaf), who wrote down three times exactly where the apps left people stuck, to [@kyya](https://github.com/kyya), who found why Windows was turned away ([#335](https://github.com/supercorp-ai/superci/issues/335)), and to [@CantrellJax](https://github.com/CantrellJax).

## 0.33.1 — 2026-12-30

The last step before a first job, made clear

- **The last step before a first job says what to do**: Overview explains a route job in one sentence, and offers a prompt for your coding agent beside Set up workflow, which has it too. It spoke of the default queue and its runners.
- A first job that did not start because its workflow has no route job keeps the setup open and says so. Overview went on to figures at zero, and the reason was cut off before the useful part. The job's own page has the button that writes the route job.
- **Where only a Mac is connected, the setup offers `superci/arch=arm64`**, in Overview, in Set up workflow and in the coding agent's prompt. A Mac's Linux machines are arm64, and `superci` alone asks for x64, so a first job copied from there had nowhere to run.

## 0.33.0 — 2026-12-30

Each provider's free minutes, used and left, and TestMu as one more provider

- **Providers shows what each one was used for this month**: the minutes your jobs ran there, a bar with the free minutes or credit left, and what it cost past them. Each provider's own page says the same, with how many free minutes a minute on each of its machines uses, and so does `superci runners list`.
- **A running job holds back only the free minutes it is likely to use**: half as long again as the longest of its last five runs, plus five minutes. Every running job held back an hour, so a provider with 540 free minutes left got no more jobs once nine were running. A job that has not run before still holds back an hour.
- A job that no machine took, such as one cancelled while it waited, uses no free minutes. It was counted as at least one.
- Providers says why a provider gets no jobs now: its free amount is used up, or all kept for the jobs running there, or its jobs wait without starting. It said "Not ready" for each.
- A GitHub App that also asks people for something when they sign in, such as their email address, is not said to wait for an owner's approval: there is none to give.
- **Usage counts a job at another provider while it runs**, such as Blacksmith: it was in the list at once, but in the figures above it only once it had ended.
- **A running job's page marks the step it is at**, with a small turning ring where the step's time will be.
- An outside pull request that asks for a size GitHub does not have gets GitHub's own machine of the same architecture. It went to an x64 one whatever it asked for, and was not listed.
- The machine picker names every provider in your order that has the machine picked. Providers such as Blacksmith and your own computers were always greyed there.
- A provider's row says "Used up" only where no more jobs go, not where they go on past the free minutes.
- Routing's menu says what holds a provider's jobs at once by that provider's name, or that your computers run as many as they have room for. It named your AWS account for all of them.
- Trying a stopped AWS setup again goes on with the account that was picked, with several signed in to.
- A connection to GitHub or a cloud that was interrupted for a moment is taken up again. It was said as no answer.
- **Moving to another control plane brings every queue along**, with its machine, limits and rules, and a provider you took out of the order stays out. Only the default queue came along, and a move stopped where that one was not called `standard`.
- A provider added to one queue alone (`superci runners create cloudflare --queue=NAME`) stays out of the default queue. It could be put at that one's end a moment later.
- **Connect a provider has a search**, by name and by what each one has, such as "macos" or "free". It opens with the first eight of 47. Your own computer is among them now, where it was the last of all.
- **Overview and Runs follow your jobs by themselves**, every few seconds while something runs or the first job is waited for. The dashboard read them again only when its window came back to the front, so Overview went on saying "Waiting for your first job" after that job had passed.
- **A job's wait is counted from when it could run**, on every page. Overview's median, the job's log and what Auto placement learns from counted from when GitHub made the job, so a deploy held an hour for an approval counted as an hour's wait for a machine.
- Jobs on GitHub's own machines are not counted as cheaper than GitHub. Overview said "below GitHub" for a job on GitHub's free minutes.
- The first time under Usage's chart stands at its own bar. It was at the left edge, up to six hours early.
- Set up workflow says what each further job in the file needs when jobs go through a route job, and an empty Repositories page leads straight there.
- The workflow that Set up workflow writes uses `actions/checkout@v7`, the version GitHub has out. It was `@v5`.
- **A route job that no runner took is tried for as long as it waits**, up to a day: after 2, 4, 8, 16 and 32 minutes, then once an hour. SuperCI gave up after three tries, and the job stayed waiting until somebody ran it again. On 30 December GitHub took hours to let repositories just added to a runner group use its runners ([its report](https://www.githubstatus.com/incidents/2cybvqg9d47d)).
- A job whose repository a runner group leaves out no longer promises a start within five minutes of the change: that depends on how soon GitHub applies it. It still starts by itself.
- A route job whose runner was handed another run's is tried again at once. It waited for the next look, up to five minutes later.
- **Two SuperCIs that take each other's jobs are told apart.** GitHub gives a waiting job to any runner with its label, and every SuperCI starts with the label `superci`: two on one organization each ran some of the other's jobs, and failed what they had no place for, with nothing said. Now every page and `superci status` say so as soon as it happens, with which machines take them, and lead to where you add a label of your own. A job the other one ran is shown as it ended, with the machine it ran on: it could be said to be cancelled.
- BuildPulse's logo is solid: the moving blocks of Routing's picture showed through its letter.
- **TestMu is one more provider**: its Embody Runners, x64 and Arm Linux of 2 to 32 CPUs and Macs, billed by the whole minute. 600 free minutes, once, on x64 with 2 CPUs and no card asked for; every other size needs one of its paid plans. Like Blacksmith, it takes jobs through a route job. Asked for by Sparsh Kesari ([@SparshKesari](https://github.com/SparshKesari)) of TestMu, with its facts, in [#326](https://github.com/supercorp-ai/superci/issues/326).
- Cirrus Runners is no longer among the providers that are coming: it takes no new customers.

## 0.32.1 — 2026-12-30

Control planes at Cloudflare that also run jobs there can be updated again

- **A control plane at Cloudflare that also runs jobs there can be updated again**, and Cloudflare's machines can be added to one that has none. Cloudflare refused both since 0.29.0: "Identifier 'j' has already been declared". Nothing was uploaded, so such a control plane went on as it was. The fix is in the program on your computer: bring that to 0.32.1, then update the control plane as always. Control planes at AWS and Modal, and those at Cloudflare that run no jobs there, were not affected. Found and fixed by Alex Pan ([@HelloAlexPan](https://github.com/HelloAlexPan)) in [#320](https://github.com/supercorp-ai/superci/pull/320).
- **What a release sends to a cloud is started before it is released.** SuperCI's tests compared it with what was expected and never ran it, which is how this got out. Now they start it: for Cloudflare in Cloudflare's own runtime, for AWS Lambda and Modal the way each of them does. In [#321](https://github.com/supercorp-ai/superci/pull/321).

Thanks to Alex Pan ([@HelloAlexPan](https://github.com/HelloAlexPan)), who found this, worked out which releases have it and sent the fix.

## 0.32.0 — 2026-12-29

Free only, for the whole CI or a queue, and larger machines at Cloudflare

- **Free only, for the whole CI or for a queue.** Jobs then run only where they cost nothing: on your own computers, within a provider's free minutes, what Cloudflare includes and Modal's credits. Choose it where Routing says what may be spent, in a queue's Limits, or with `superci limits update --monthly-usd=free` and `superci queues update NAME --monthly-usd=free`.
- **At a limit, what costs nothing goes on.** A limit of the whole CI's or a queue's, once reached, stopped jobs on your own computers and within free minutes too. Now they run, and a job with nowhere free to go says which limit it is.
- **Cloudflare machines of up to 8 CPUs, 24 GB of memory and 40 GB of disk, for jobs that ask for one.** The default stays 4 CPUs, 12 GB and 20 GB: the most there was until Cloudflare doubled it for every account on 17 December. A job that asks for more gets it at Cloudflare when its label names Cloudflare, as `superci/provider=cloudflare/cpu=8` does, or when nothing else in your order can run it: such a job failed before. Every other job goes where it went. By Alex Pan ([@HelloAlexPan](https://github.com/HelloAlexPan)) in [#315](https://github.com/supercorp-ai/superci/pull/315).
- **Zipline is one more provider**: x64 Linux runners of 2 to 64 CPUs, with 6,000 free minutes a month on 2 CPUs and no card asked for. Like Blacksmith, it takes jobs through a route job. By Shmuel Hizmi ([@shmuelhizmi](https://github.com/shmuelhizmi)) of Zipline in [#299](https://github.com/supercorp-ai/superci/pull/299).
- **What waits for you is said where you look.** A computer waiting for approval was shown only on its own page. Now Providers has a dot in the sidebar, and Overview and the Providers list say it with a button.
- **A provider says what it still needs**, GitHub or its own App on your organization, with the button for it, where it said "Connected". It gets no job while GitHub says that its App is not there, and is looked for again when you come back from installing it. One installed on chosen repositories says so, with where to choose more, also on a job that waits there.
- **What SuperCI may do on GitHub has a page of its own**, under Control plane → Permissions: each permission with what it is for. When a version can use one more, Overview says what for, with a button to accept it on GitHub, a link to pass on to an owner, and Not now. Nothing stops until then, and it is used as soon as it is accepted.
- **A job says why a provider did not take it**, such as "Blacksmith has no free minutes left for another job". Of one that a route job had sent on, it said that its workflow has no route job.
- **A job that free minutes cover is said to cost nothing.** Routing and the job's page estimated it at the provider's full price. That price is still there when you point at it, and Auto's preview now picks as Auto does. Past the free minutes, what a job cost at Blacksmith or another such provider is on its page, in its run and under Usage, which left it out.
- **Long lists of repositories show a few**, those in use first, with a button for twenty more and a search over all of them: on a provider's page, on Code hosts, in Settings and for the cache.
- Blacksmith's free minutes are counted as Blacksmith counts them, each job rounded up to a whole minute.
- The search on Providers finds again: it did nothing.
- The machine picker says who runs a machine among the providers in your order. One turned off was listed too, and could be all that ran it.
- Opening a release in the dashboard's Changelog turns its arrow only, not the shield beside it.

Thanks to Alex Pan ([@HelloAlexPan](https://github.com/HelloAlexPan)), who saw that Cloudflare had raised its limits and brought the larger machines, and to Shmuel Hizmi ([@shmuelhizmi](https://github.com/shmuelhizmi)), who added Zipline.

## 0.31.0 — 2026-12-29

A dashboard for your team, on a server of yours

- **A dashboard for your team, on a server of yours**: `superci server --url=https://ci.acme.dev`. Everybody signs in with GitHub, GitLab or Tailscale, and is a Viewer, an Operator or an Admin; whoever leaves your organization is out within the hour. It also comes as an image, `ghcr.io/supercorp-ai/superci`, and starts on Render in a few clicks. The dashboard on your own computer (`superci dashboard`) stays as it is: **Settings → Access → Share** says each way. Asked for by [@artile](https://github.com/artile) in [#3](https://github.com/supercorp-ai/superci/issues/3).
- **`superci join https://ci.acme.dev` on a teammate's computer**: they approve a code in the browser, and `superci` works there as them, with no sign-in to a cloud. A server with a certificate of your company's own is trusted where that computer trusts it. Read keys and run keys are somebody's now and end with them. New commands: `superci server`, `superci join`, `superci people`.
- **Setting up asks one thing at a time.** Where your control plane runs is a page with one question, its progress says what is being made and how long each part took, and a pressed button shows that it works. Until your first job, Overview is one card: the way a job takes from your repositories through the control plane to your runners, each part lit once it is there, and the step you are at under it, the last one the line to change in a workflow. It was a page of zeros.
- **Settings > Access says whose each computer is**, and removing one asks first. A computer whose access has ended is told so for changes too, where it said that the control plane did not answer.
- **A job waits for a provider that is down for a moment.** Its three tries were used up within seconds on a busy control plane, and it failed. While what starts its machine does not answer, it now waits, asked again every 20 seconds and then every minute, up to a quarter of an hour (an hour when it is GitHub itself).
- **Jobs a route job sent to a runner service are in Runs and Overview**, with how they ended, how long they took and what they cost past the service's free amount, like any other job. SuperCI needs GitHub's job events for it, which its App gets already.
- **A provider taken out of the order can be put back.** One still connected but in the order no more was not shown on Routing at all. A provider connected again goes back into the order.
- **For those who build a control plane on SuperCI's crates**: it can be under a path (`Config::public_url`), its GitHub App's key can be kept by a key service that signs and never gives it out (`App::pem` empty), rules over a CI can come from outside its settings (`rules::Rules`), what a message says to do can name a page in place of a command (`ways`), an AWS account can be connected by a stack its owner runs, made of the same policies (`permissions`), and a front that signs people in itself says who asks (`Config::asker`). The dashboard is a library too (`superci` without its default features): a program of yours can serve its pages, WebAssembly included (`place::Place`, `host::Host`).
- **SuperCI for Mac goes on serving when it restarts for a new version**, with the jobs that run on it. With a job running, it quit once that ended, and did not open again.
- **A stranger can no longer keep your computers from joining.** Anyone may ask a control plane for a code to join with, twenty at a time in all; it is twenty from each network now.
- **Two macOS jobs run at once on a Mac whenever there is room for both**, the most Apple allows. The Mac app has no "allow two" to press any more, a Mac set to one before runs two after its update, and `superci-host serve` starts with two where `--macos-jobs` does not say.
- A run from a computer on a control plane in AWS says how each step went. Its runner tells several things at once, and one could take another's place: a step was shown without its result, and a run could wait longer for its summary.
- After signing in to AWS, the browser could say "This Cloudflare sign-in has expired" though it had worked: AWS's answer had come twice. It says that you are signed in now.
- A control plane in Modal with tens of thousands of records keeps up with them. Modal lists some 120 a second, so its daily read of all it keeps (without which Modal drops them) took over ten minutes and was stopped, with an email about each time, and once an hour jobs waiting for room waited five minutes more. Both now go on beside its other work, with the time they need.
- A queue that could run nothing already no longer keeps other settings from being saved.
- Providers lists a runner service that is the only one, and pages open sooner: what each cloud role still lacks is asked only on Control plane, where it is shown.
- When your system goes from dark to light with the dashboard open, its tabs go along. The one picked stayed black, with black words on it.
- Libraries with published security fixes are updated, among them the ones that check certificates and read JSON. No way to use any of these against SuperCI is known.
- **The Mac app shows how much of your limits jobs use.** "Allocated to jobs" on This Mac, and the bars in the menu, showed what was left as if it were all you give: 4 of 8 CPUs, where you give 12. Now it is 4 of 12, the same limits as on the Resources page. Memory is counted at what jobs hold now, as they give back what they do not use.
- **The Mac app says what uses your memory when it is short.** While a Mac is short of memory it takes no further jobs, and the warning said only that. Now it names the program that holds the most, such as "Most of all Safari (20 GB)". Click it, on This Mac or in the menu, for the list: every program with its icon and what it holds, its helpers and web pages counted with it.
- **"Up to $… on GitHub" on the Mac app's Recent jobs opens when clicked** and says how it is counted: how many of the jobs it is of, at what price, and which are left out. It showed only when the pointer rested on it.

## 0.30.0 — 2026-12-27

More jobs at once on your own computers, and waiting jobs start sooner

- **A machine that does not come up no longer holds up other jobs.** When a provider kept SuperCI waiting for a machine, up to a minute, no other job that waited was started meanwhile, even with room at another provider. Now the others start while it waits, and room that frees up in that time is used at once. Jobs that wait are also started six side by side, where it was one after another. Forty jobs of 20 seconds with room for ten at E2B took 141 seconds, where they took 166, and 152 beside eight jobs at Daytona, where they took 204 (the middle of three runs each).
- **Machines at E2B, Daytona, Freestyle and Blaxel no longer stay up after their job.** GitHub gives a job to any free runner, so a machine sometimes ran another job than the one it was started for. When that happened just as it came up, SuperCI lost track of it, and it stayed up until its time was over, up to an hour, paid for and taking one of the plan's places. Now it is deleted once its job is over.
- **The Mac app's Resources page shows more jobs as they start to fit.** Drag CPU or memory and a block appears for each job there is room for. One in outline has the CPUs and memory, and something else keeps it out: a line below says what, with a link to change it.
- **On a newly paired Mac, only what you give jobs limits how many run.** There is no "Jobs at once" to set. A Mac paired before keeps its number until you remove it, on the same page.
- **A Linux job's disk grows on a newly paired Mac.** Each job counts as 14 GB, what GitHub promises, so more fit at once, and may use up to 60 GB while the Mac has room. With less than 10 GB left on the Mac, the job furthest past its 14 GB is stopped, and its page and log say so. A job that asks for more in its label (`superci/disk=40`) has that kept for it. A Mac paired before has it once you set "Can grow to" in Advanced limits, and any computer with `superci-host serve --disk-gb=14 --disk-grow-gb=60`.
- **A job that waits for your own computers says what they are short of**: "MacBook Pro is short of memory (7 GB left for jobs, 11 GB needed)", or CPUs, disk, or the image still being made, in place of "no computer with room for it now". The memory needed is what the job's last runs used, with room to grow, where the computer keeps count of it.
- **macOS jobs are a switch in the Mac app, on or off.** How many run at once, one or two (Apple's limit), follows from the CPUs, memory and disk you give, which the Resources page now counts for them as well. A Mac set to one before stays at one until you press "allow two" beside the switch.
- **Your own computers run `image=ubuntu-slim`**, GitHub's small image, beside their default one: a job picks it with `superci/image=ubuntu-slim`, and the computer gets it (about 2 GB to download) the first time one does. It is x64 unless the label says `arch=arm64`, so a Mac with Apple silicon needs "Run x64 Linux jobs" on for the plain label. A computer above Modal or Cloudflare in your order now takes these jobs first.
- **"Linux image" in the Mac app is now "Default Linux image"**: what a job runs on when its label names none.
- Docker works in x64 jobs on a Mac from an image without `kmod`, as small images are: it was meant to be added as the image's disk is made, and was not under Rosetta.
- The warnings in the Mac app's menu have room around them, and are said in fewer words.
- The Mac app's switches are blue when on also while another window is in front, where macOS had them grey, on or off.
- Saving in the Mac app no longer moves the job disks slider for a moment, and the dots of the menu in its sidebar are in the middle of their button.

## 0.29.0 — 2026-12-26

Images of your own, for jobs on Macs, Linux and Windows

- **A job can start from an image of your own: a `Dockerfile` in its repository.** Put it in `.github/images/ios/Dockerfile` and write `runs-on: superci/os=macos/image=ios`. The first job that names it makes it where it runs, and the next ones start from what was kept. It works on your own Macs and Linux computers, on AWS (Linux and Windows), Cloudflare and Modal. A job gets the image of its own commit: a pull request that changes the file gets the changed image, and every other job keeps the one before. A line that fails fails the job, with its error on that line of the file. Windows machines run the lines in each job, and keep nothing. It began with [nathanpalmer](https://github.com/nathanpalmer)'s [#206](https://github.com/supercorp-ai/superci/pull/206), which let a Mac put your own tools into its macOS image.
- **GitHub's images by GitHub's own names**, to start from as they are or to build on (`FROM superci/xcode-27`): `macos-26`, `xcode-27`, `ubuntu-26.04`, `ubuntu-24.04`, `windows-2025`, and `ubuntu-slim` on Modal and Cloudflare. `xcode-26.3` is the one with that Xcode, for any Xcode 26 or 27, and `macos-26-base` and `macos-27-base` have none. `superci images retrieve xcode-27` prints how it is made.
- **macOS jobs with Xcode on your own Macs.** `superci/image=xcode-27` runs on a Mac that has an Xcode 27 in Applications: SuperCI copies it into the image, with the iOS simulator and GitHub's tools for its Macs: Homebrew's, Ruby with CocoaPods and fastlane, Node.js, Python, Rust, Java, PowerShell and Android's SDK. The [guide](https://superci.dev/docs/images) lists what is left out for its size. A name without a number means the newest one all your Macs have, so a job never passes on one Mac and fails on another. `superci/os=macos` alone stays as it was, small and without Xcode. A macOS job with an image needs about 110 GB of free disk.
- **When no Mac has the Xcode a job needs, SuperCI says which, where to get it, and what waits for it**: on the job's page, in its log, on the new Images page, in `superci xcodes list` and in the Mac app, whose window takes Apple's file from your Downloads, checks Apple's signature and puts it in Applications, or sees that it is there already, by whatever way it came. Apple asks you to sign in on its own site for it; SuperCI sees nothing of that. Until then a job that names it in its label waits, or goes to the next place in your order that has it. Once it is there, one button runs the jobs that were stopped.
- **A route job can send a job with an image of its own to GitHub's runners**: `ios: { runs-on: superci/os=macos/image=ios, or: macos-26 }`, by your runners' order. The step `uses: supercorp-ai/superci/image@v0` makes the image there, and does nothing on a machine started from it.
- **One image for several repositories**: `image=acme/images/ios@v2` is the folder `ios` of `acme/images` at its tag `v2`, read as GitHub reads a shared action, and refused where GitHub's own rules refuse one.
- **GitLab jobs take images the same way**, with the folder in `.gitlab/images/`: `tags: [superci/os=macos/image=ios]`. With it, GitLab jobs run on macOS and Windows for the first time, and on Modal when their tag names an image. The names of GitLab's own Macs' images (`macos-27-xcode-27`) are taken too, in the tag. A Linux job without an image in its tag runs in Docker, as before.
- **`superci images build ios` makes an image from the files on your disk**, before any push, on your own Mac or Linux computer, and `superci images shell ios` opens a shell in it, or in the build that failed. A run from your computer (`superci runs create`) has the image your files say, too.
- **Images**, a new page of the dashboard, and `superci images list`: each image, where it is kept, its size, when it was last used, and what is being made now. An image's page lists the packages its lines installed, and says where two places have another version though the file is the same. An image is made again or deleted there, everywhere at once.
- **A job's log opens inside the app** on Mac, Windows and Linux, as it does in the dashboard: its steps, each with how it went and its time, and each step's lines with their colours, to search and copy. A failed job opens with the step that failed, and a running job's lines show as they come. Before, **Recent jobs** opened a text file in another program, and it held only what the job's machine said, not its steps.
- superci-host keeps each job's steps on its computer (`logs/<job>.steps/`), its secrets masked by GitHub's runner as on GitHub: at most 100 MB a job and 500 MB in all, for its last 20 jobs. A job that ran before this release, and a GitLab job, shows what its machine said.
- The Mac app is in the Dock and the app switcher while one of its windows is open, with Edit and Window menus, and in the menu bar alone once it is closed. Its window can be made larger.
- The Mac app's **Restart** mark beside General has its full width. It was squeezed.
- Depot's, Bitrise's, Freestyle's, RWX's and Scaleway's dark logos sit on white in the dashboard, where they could not be seen in dark mode.
- **Twelve more runner services** SuperCI can send jobs to, each through its own GitHub App: bead, BerryBox, BlinkVM, Boat, FFxF, FlameWill, Jog, Luxor, tempus.build, Ubicloud, WarpBuild and XenoBox (macOS). As before, each stays off until its row is in the order. Luxor, tempus.build, Ubicloud and XenoBox have each run a job for us by their label. The others have not: most ask for a card or prepaid credit first, and their sizes, prices and limits are as their own pages say.
- **Free only holds at services that charge past their free credit.** A runner service's row is free only until you set a monthly amount. Avrea, BlinkVM, Luxor and Ubicloud can go on past their credit and charge a card on file there, so SuperCI counts what your jobs cost there, and sends no more once the credit could be used up by those running (at BlinkVM and Luxor, once $5 of it is left, when they charge for more). StarSling gives its 2,000 free minutes once, and they are now counted once, not 2,000 anew each month. Avrea and StarSling were in 0.28.0 without this: their free-only rows now stop at $12 a month and at 2,000 minutes in all. To go on past that, set an amount for the row, in Routing or with `superci runners update avrea --monthly-usd=20`. XenoBox has nothing free, and WarpBuild only with a promotion code: their rows get no jobs until you set an amount. At Depot and compiler.dev only a limit you set there keeps them from charging, and the others stop by themselves only until you pay there, which is now said. What jobs come to in a trial, or in a plan SuperCI cannot see, is said at the service's prices, not as past its free amount. The dashboard and `superci runners list` say what is left of each.
- **Jobs on Daytona, E2B, Freestyle and Blaxel**, a fresh sandbox each, with an API key of yours: Providers → Connect provider → Connect, or `superci runners create daytona` (`e2b`, `freestyle`, `blaxel`) with the key in `SUPERCI_DAYTONA_KEY`. Daytona shows an API address with each key: give it too when it is not `https://app.daytona.io/api` (`--url=`). The provider checks the key first; it is then kept in your control plane's secrets alone, never shown again and never given to a job. Blaxel's is a personal API key: it refused a workspace's inside its sandboxes. Machines are x64 Linux on Ubuntu 24.04, with fewer tools than GitHub's runners have. Daytona's own are Debian, so SuperCI has it make an Ubuntu one: the first job of a day there waits about 25 seconds longer for it. Below its Tier 3, Daytona lets a job reach only [the sites it allows](https://www.daytona.io/docs/en/network-limits): package registries, GitHub and the like. Each runs 10 jobs at once unless you set another number (Daytona 5). When your account there runs fewer (on Daytona's and Blaxel's first plans, two of 2 CPUs), the next job goes to the provider after it in the order, or waits until one ends. Freestyle's and Blaxel's machines grow with their plans (Blaxel's: 2 CPUs and 4 GB on its free tier, 4 and 8 from its Tier 1), and E2B's run longer on Pro: say yours with `superci accounts update freestyle --plan=pro`. Disconnecting deletes the machines SuperCI started and the key. Each has run a job for us, Docker included. GitLab jobs do not run there. On a control plane in Modal, everyone in your Modal workspace can read the keys, as they can its other secrets.
- **Jobs on Daytona, E2B, Freestyle and Blaxel start sooner.** Daytona's and E2B's machines have GitHub's runner in their image, where each fetched and installed it for each job. When GitHub has a newer runner, a machine fetches that. E2B's image is made when its key is given: give the key again to have the new one. Freestyle's and Blaxel's machines no longer install what they already have.
- **Freestyle's machines have GitHub's runner in them too.** Each job fetched it, some 140 MB, which alone used up the 50 GB of data a month of Freestyle's free plan in about 350 jobs (half as many without a card on the account). Now the first job of a day fetches it, its machine is kept as a snapshot in your Freestyle account before the job is given to it, and the next jobs' machines start from that. A snapshot goes by itself after a day, one for each size of machine used.
- **A job left with no machine gets one again.** GitHub gives a waiting job to any runner with its label, so jobs of a matrix pass their machines around, most often under `max-parallel`, where GitHub tells of jobs it still holds back. The last of them could be left with nothing coming for it: shown as done here, and queued at GitHub until it gave the job up a day later. GitHub is now asked about such a job within a minute or two, and a machine is started for it.
- **A machine is no longer ended under a job it has just been given.** Jobs of one label pass their machines around, and the control plane goes through them once a minute, asking GitHub about each. A machine that went to a waiting job in the middle of that, with many jobs running, could be ended by what had been read before: the job stood still, and GitHub failed it ten minutes later. A machine's job is now looked at again before the machine is ended, and one that has gone to another job is left to it. A job that was left shown as running after this, its cost counted on, ends within minutes of the update. So does a job of a few seconds whose beginning GitHub told late, which could be left the same way.
- **`docker build` on Cloudflare reaches the internet.** A step that downloads something (`RUN apk add …`, `RUN npm ci`) failed there, as Docker's own network reaches nothing in Cloudflare's machines. A build now has the machine's network, with `docker build`, `docker buildx build` and the builders of `docker/setup-buildx-action`. One that names a network keeps it. `docker run` still needs `--network host` there to reach the internet, and an image built by Compose `network: host` under its `build:`.
- **AWS jobs start sooner with several spot regions.** Each region's machine types and prices are read at the same time, not one region after another.
- **A run from a computer with many jobs starts them sooner on a control plane in AWS or Modal**: four at once, not one after another.
- **A limit on jobs at once holds for jobs that arrive in the same moment.** Each counted what was running before the others were written down, so a few more than the limit could start. They are now placed one at a time wherever such a limit applies.
- **A control plane in Modal answers with more than 50 jobs running from a computer.** Each of their runners keeps a request open there, and past 50 nothing else got in: a job was marked as ended up to five minutes late, its machine paid for until then.
- **A job that waits for room starts sooner.** It is looked at two seconds after another job left, where that took up to 20 seconds, and up to a minute on a control plane in Modal.
- **GitHub's events a control plane's host did not let in are recovered.** On 24 December a control plane in Modal got none for 25 seconds: Modal answered GitHub itself, with 408. Such events were never asked for again, so jobs waited up to two minutes for a machine, and ended ones stayed listed as starting. The control plane now asks GitHub for them within a minute, as it did for events answered with an error of 500 or more. The same goes for 429, AWS's answer when an account runs as many functions as it may.
- **A job whose end GitHub's events never told of is ended within ten minutes or so.** It was listed as running, and could keep its machine, until its longest time had passed (six hours). GitHub is now asked about jobs that have run five minutes or more, and about jobs whose machine is over with no word of their own end: one of those, run by another job's machine, stayed listed as starting.
- **A control plane in Modal answers GitHub while many machines start.** Its programs could all be busy with starts, half a minute each on some providers, and GitHub gave up on events after ten seconds. Four of sixteen are now always there for events and the dashboard.
- **A cancelled job whose machine would not start no longer fails a newer one.** After three failed tries a job is failed at GitHub by a small runner with its label, and GitHub gives that runner any job waiting for the label. A job cancelled meanwhile got one too, so it could fail the job of the push that replaced it. GitHub is now asked first whether the job still waits, and when it is cancelled just after, that runner is taken back.
- **A job says so when a provider's allowance for the month is used up.** Freestyle's free plan has 50 GB of data a month and refuses machines after that. Jobs waited there as if another job's end would make room. The next provider in the order takes them now, or they fail with what Freestyle said.
- **A job whose runner GitHub gave to another job always gets a machine of its own.** When that happened in the moment the other job's machine was being asked for, and none could be started, the first job was left waiting with nothing coming.
- In a new AWS account, which runs ten functions at once, runs from a computer leave a control plane there more room to answer: a runner waiting for word is answered after 8 seconds, not 20.
- **A label that names no size gets what GitHub's `ubuntu-latest` is, on every runner service**: 2 CPUs or more, on Ubuntu 26.04 where the service has it. Before, it got the service's smallest: 1 CPU on BuildPulse, Celesto, Homemade and runners.io. These use their free minutes or credit faster; `superci/cpu=1` keeps the smaller machine. Such a job moves to Ubuntu 26.04 on BuildPulse (from 24.04) and on runners.io (from 22.04); `superci/image=ubuntu24` gives it 24.04.
- **`provider=` in a label takes any provider**: a runner service (`superci/provider=blacksmith`, in a route job) and your own computers (`superci/provider=computers`), as it took AWS, Cloudflare and Modal. One not in the order is refused, saying what is.
- **A control plane in Modal starts AWS machines too.** The dashboard and `superci runners create aws` offered it, then failed with "no AWS connection in progress". Moving a control plane to Modal takes its AWS runners along, as a move to Cloudflare does.
- **A control plane in Modal is many times faster.** It remembers what it keeps in Modal, where it asked for each record again and again, one after another. With 29 providers connected, its status took 28 seconds and now takes under one, and its part of starting a job went from about 8 seconds to 2. Many jobs queued at once no longer wait for each other's records to be written.
- **Its lists of jobs and runs are there at once too.** After a quiet while, or an update, a new container listed all it keeps again: the first look at jobs or runs took some eleven seconds each. A container that is done now hands what it remembers to the next one. And runs not listed before get their numbers from GitHub side by side, on every control plane.
- AWS, Cloudflare or Modal removed and added again gets jobs again: it goes back at the end of the order. Before, it was connected but stayed out of the order until put in by hand.
- Celesto's jobs are counted by the second, as its page now says, in costs and in choosing where a job goes. Whole minutes were assumed.
- The dashboard open in several tabs shows each its own page. When two tabs opened a provider, a run, a job or a queue at about the same time, both showed the one asked for last.
- The dashboard's **Disconnect** dialog says in plain words what happens to jobs running there.
- **A route job no runner got says why.** In a repository your organization's Default runner group leaves out, GitHub gave the route job to no runner, and its run waited with no word anywhere. The dashboard, `superci status` and `superci runs list` now say so, with a link to the group on GitHub. Once the group includes the repository, SuperCI takes the job within five minutes. Before, the run had to be started again.
- **A job GitHub would give to none of your runners gets no machine.** In a private repository your organization's Default runner group leaves out, a job had machines started for it that could never take it, and it stayed queued at GitHub. It now waits with no machine, and its page and `superci jobs list` say why, with a link to the group on GitHub. Once the group includes the repository, the job starts within five minutes.
- `superci runs create` says when a job's `runs-on` reads as a SuperCI label with a machine (`NAME/key=value`) but names none of this CI's labels: the job runs on the default machine, as before, and the note names the CI's labels and the label it likely meant (`myci/provider=cloudflare`). Before, such a job's `provider=` and other keys were left unread without a word.
- **A plugin for coding agents.** In Claude Code: `/plugin marketplace add supercorp-ai/superci`, then `/plugin install superci@superci`. In Codex: `codex plugin marketplace add supercorp-ai/superci`, then `codex plugin add superci@superci`. It carries the `superci` skill, which now also moves macOS jobs to your own Mac, adds the route job for runner services, and runs a repository's workflows before a push. The skill moved to `plugins/superci/skills/superci`; `npx skills add supercorp-ai/superci` works as before.
- **A Mac running jobs costs its control plane fewer database writes.** The memory a job's VM keeps moves all the time, and each move wrote the Mac's whole record: about 20 times a minute. It is now written at once only when it could decide where a job goes: when the Mac has less memory than its record says, or a GB more, and a further job could use it. Otherwise it is written about twice a minute. A job still starts on a Mac only if it fits the memory the Mac has at that moment.
- A queue can have a macOS machine when your own Macs, or GitHub's runners, are in it. Before, it was refused, as your computers were taken for Linux. The queue's **System** offers macOS too.
- A job that only a computer that is off could run (a macOS job, with the Mac asleep and another computer on) waits for it, or goes to the next place in the order. Before, it was refused for good.
- In a route job, a fork's macOS or Windows job whose size GitHub does not have runs on GitHub's standard macOS or Windows runner. Before, it ran on `ubuntu-latest`. Where GitHub has none of its architecture, the route job says so.
- A macOS job on your own Mac finds what it installs with Homebrew, or in `/usr/local/bin`, without adding it to the PATH itself.
- macOS jobs on your own Mac use Turbo's, Nx's and Bazel's build cache with nothing to set, as Linux jobs do. The guides said so, but the tools were never told where it is, so they kept nothing between jobs. A workflow's own settings still come first.
- Turbo's, Nx's and Bazel's build cache tells a tag, and a fork's pull request in a private repository, from a branch of the same name. Each keeps entries of its own, and reads the default branch's. The default branch's own are written only by jobs GitHub's signed token, or their runner before their first step, and GitHub's record of the run show to be the repository's. Nothing needs updating or changing for it. Where a job's token is not seen (it runs no JavaScript action, `actions/checkout` is one, before its build, or a Mac's superci-host is an older one), that first job writes none; from the repository's next one its runner is asked instead, in a "Set up runner" step, and they are written as before.
- superci-host keeps each job's folder on your computer readable by your user alone, from the moment it is made. Where its folder was one others could open, they could read the job's one-time runner registration.
- **A job's log on AWS is sent in fewer pieces**, so a busy job costs the control plane about a fifth of the requests and writes. A Linux machine sent what its job wrote every two seconds, read or not. It now sends it at once after a quiet while, else every ten seconds, and every two seconds while someone has the job open, for a run from a computer, and once AWS takes a spot machine back. Every line is still sent. A machine that dies with no warning can lose its last ten seconds of lines, up to two before.
- **A push that cancels a run no longer leaves its own jobs waiting a minute, at times.** The cancelled job's machine was ended just as GitHub gave the new job to it, and GitHub took a minute to give it out again. That machine now stays 20 seconds, and the new job starts on it at once.
- **A job on AWS or a computer of yours that uses all of its machine's memory fails the step that did, as on GitHub.** Linux stopped the runner along with it: the job was said to be cancelled, and its steps with `if: always()` never ran.
- A step's lines are no longer cut short in what its machine sent: GitHub's runner deletes a step's page a second after the step ends, often before it was read, and more than 4 MB written within two seconds was dropped. The page is held until it is sent whole, 3 MB at a time.
- **Security:** the filter on the dashboard's Runs and Jobs lists keeps its period as data. Before, it was put into the page's script as the address had it, so a link made for that could run code in your dashboard once you applied a filter there.
- **A control plane in AWS keeps its cache when it has not been updated for a month.** The bucket's rule that removes what is older than 32 days took the programs its machines fetch to use the cache too, and only an update put them back: jobs then ran without this cache, on GitHub's own, with nothing said. The rule now names what it removes, and those programs stay. Your next update sets it, and puts them back if they are gone; cache entries go when they did before.
- A job that waits for your computer says why that one takes none now, as when it is short of memory, paused, or still making the image its jobs start from, in place of "free slots 0".
- A job that fails because a step picks an Xcode its machine does not have says so above its log, with the label that has it.
- A macOS job on your own Mac reads and writes text as UTF-8, as on GitHub's Macs (`LANG=en_US.UTF-8`; a job's own `env:` comes before it). Ruby and others took it for ASCII. Found by [nathanpalmer](https://github.com/nathanpalmer) in [#206](https://github.com/supercorp-ai/superci/pull/206).
- Making the macOS image no longer stops at Setup Assistant's list of languages on macOS 27.3, which shows more kinds of English before the others. By [nathanpalmer](https://github.com/nathanpalmer), from [#206](https://github.com/supercorp-ai/superci/pull/206).
- Apple's download of macOS on your own Mac (19 GB for macOS 26, 24 GB for macOS 27) goes on when the network was away for a few minutes. It gave up within about a minute, and the job that waited for it failed.
- **A connection a job says nothing on for a minute stays open on your own computers**, as it does on GitHub's machines. It was cut after 60 seconds: a request whose answer took longer failed with "Connection reset by peer", and so did a database's or an SSH connection left idle. The connections of a machine that is gone are still let go.
- A macOS job on your own Mac starts after the Mac itself was updated. A machine saved before the update could not be resumed after it, and the job did not start; it is now started anew.
- A macOS job's machine has two minutes to start on a Mac that is busy with other work, not one: a job could fail there after three tries.
- **A run from your computer (`superci runs create`) goes on when the computer that runs its job is lost**: turned off, away from the network for three minutes, or started again in the middle of the job. The job is started again, once. It stayed "running" until its time limit before, six hours unless set.
- A run from your computer that was cancelled after its job's machine was lost is said to have failed. The list of runs showed it as "running" for good.
- A job cancelled just as its machine was being asked for gets none. The cancelling was missed in that moment: a machine came up for nobody and was ended a minute or two later, and a job that waited for room on your own computer went on waiting, then started one.
- **Many jobs that wait ask GitHub and AWS for no more than one does.** Each job that waited for room (on your own computer, for a spot machine, at your AWS account's limit) registered a runner at GitHub and took it out again every twenty seconds: with some fifteen of them waiting, that was more than the 5,000 requests an hour GitHub gives an App, and no job could start until the hour was over. Now a job for a computer with no room registers nothing, and of jobs that wait for the same machine on AWS one asks. A job whose wait has nothing new is not written again either, which was most of what a control plane wrote.
- Of more than twenty jobs held for an approval at GitHub, twenty are asked about each minute, and any that GitHub says it let go at once.
- A job whose start was stopped by a store that did not answer for a moment is started again in a second, not two minutes later.
- What a line of an image's Dockerfile said last is shown whole on a busy machine: its last words, often why it failed, could be missing.
- `superci jobs retrieve --run=ID` of a run that was run again gives its job's last run. It asked which of two jobs of the same name was meant, which nothing could answer.
- The small runner that fails a job nothing can run is taken back from GitHub once nobody waits for it, also where GitHub gave it another job with the same label. One left over failed the next job with that label for up to ten minutes, also once a place that can run it was added.
- **A job in a queue that does not take every run (one that refuses forks' pull requests, say) is no longer refused when GitHub gives it a machine started for another job.** It failed before its first step with "SuperCI could not ask its control plane whether this job may use its queue", most often after the other job was cancelled while its machine was starting.
- The page of a job whose machine is on its way no longer says "It did not start" beside it.
- A job that GitHub gave to the runner of another job says which of your computers it ran on. It said that no computer had room for it.
- A Mac that takes two macOS jobs at once takes one while it makes a newer macOS ready for them, whose own VM is the other of the two Apple allows. A job was given to it then all the same, and its VM did not start. A VM refused because two run already, whoever runs them, is started once one has ended.
- An image being made when `superci-host` was killed is no longer made twice at once in one folder: the second waits for the first.
- A computer moved to a version whose program says it is another asks for it again in an hour, not every few seconds.
- GitHub's `macos-26` and `xcode-27` runners are known by name, at `macos-15`'s size and price.
- What a Mac keeps, on its page and in `superci hosts retrieve`, counts macOS itself, which it left out.

## 0.28.0 — 2026-12-22

Eighteen more runner services, and adding a computer made clearer

- **Eighteen more runner services** SuperCI can send jobs to, each through its own GitHub App: BuildPulse, Checklane, compiler.dev, Coreload, CRACI, Depot, flockvm, GetMac, Homemade, InstaBox, Latchkey, macCI, machine.dev, Runloft, runners.io, Sengi, StarSling and Vitko Runners. `superci runners create <name>`, or **Add** on Providers, puts one in the order. Each stays off until its row is in the order. Providers shows each one's sizes, systems and free amount; its labels, prices, plans, longest job and spend cap are in the registry (`providers/`).
- Route jobs reach runner services that take no runs from a computer, such as Avrea. Only jobs carried from a computer are refused there, and the route job says so. Before, it refused every job for them.
- A runner service's plan is its own, not your GitHub organization's. Its default plan's free minutes are counted (Homemade's Hobby: 1,500 a month). A service whose free minutes are not known (Depot, Latchkey) is no longer taken for used up, which refused its jobs.
- A free amount for Linux alone counts when a job names no machine: Runloft's 3,000 minutes a month are shown and counted, where none were.
- InstaBox's routing starts at `instabox-medium`, which every plan has. `instabox-small` is on Pro alone.
- A runner service with only Macs (GetMac, macCI) lists macOS alone among its systems, not Linux too.
- Coming, listed on Providers but not routed yet: hopx, Vercel Sandbox, Blaze, RWX, Cirrus Runners, Bitrise Build Hub, Skipbox, RunJob, Faster CI, Freestyle, Daytona, E2B, Blaxel, Tensorlake and Offstage.
- Set up's **Add runners** step, and Routing with no runners, show a row of providers' logos and how many more there are: clouds, runner services and your own computers alike. **Use it in a workflow** shows the one line that changes, `runs-on`, as a diff.
- **Add a computer** shows the computer's code under "Approve its code here", with its Approve button, as soon as it asks to join, while the dialog stays open. Before, the code only showed on the page behind the dialog, after closing it.
- On a Mac, **Open in SuperCI** fills in the pairing window when it is already open: the control plane's address, and the computer's name if empty. Before, the window had to be closed first.
- The Mac app shows how far making the jobs' images is, as a bar with its percent: the Linux image by its layers, macOS by its download and its install. While the image is made, the app says **Getting ready** and shows that bar, not "No free slots" and "Ready for jobs".
- An AWS control plane's record of a day's usage stays a few KB, however many jobs the day has. It kept every job's wait for a machine, one number a job, so it grew all day (116 KB by midday on a busy day), and each change of a job's cost rewrites it whole: about 9 rewrites a second took the 1,000 write units a second DynamoDB gives one item, writes were throttled, and at the busiest a request failed. At 400 KB, DynamoDB would have refused the record. It now keeps how many jobs waited about so long, in steps of 10%, and the fastest and slowest wait: the median wait a dashboard and `superci status` show is within 5% of the exact one, and the fastest and slowest are exact. A day's record written before is rewritten this way when a job's cost next changes it, and a control plane put back on an earlier release reads the same fastest and slowest wait and a median within 5%. ([#208](https://github.com/supercorp-ai/superci/pull/208), thanks to [@ag-andesite](https://github.com/ag-andesite))
- **Sign out of one cloud account** and keep the others ([#88](https://github.com/supercorp-ai/superci/issues/88)): `superci logout aws`, `superci logout cloudflare` or `superci logout modal`, with `--account=ID` when several AWS accounts or Modal workspaces are signed in. In the dashboard, Settings → Workspaces lists each signed-in account with its own **Sign out** button. It is refused while the workspace's control plane or runners are in that account, and says what to move or delete first. Only the sign-in on this computer goes; nothing in the cloud is deleted. Plain `superci logout` still signs out of everything.
- A job's cost that its day's totals could not take when its record was written (another write always first, or the store refusing) is kept and added by the next minute's sweep. Before, the job's record said it was counted and the day's spend, jobs and runs, or its queue's spend, missed it for good. The day's part and the queue's part are added separately, so neither is added twice.

## 0.27.0 — 2026-12-21

SuperCI for Windows and Linux, a new dashboard with Usage and search, a one-window Mac app

- **SuperCI for Windows**: a Windows PC runs your CI's Linux jobs, each in a VM of its own (OpenVMM on the Windows Hypervisor Platform, with GitHub's kernel and image as on Linux and Mac computers). Its app sits in the tray and has the Mac app's pages (This PC, Recent jobs, Resources, Images and cache, Workspaces, General); it pairs by code or by the dashboard's `superci://join` link. `SuperCI-windows-x64-setup.exe` on each release installs it for you alone, no administrator needed (Windows asks once before running it: it is not signed by Microsoft yet). Turn on **Windows Hypervisor Platform** in Windows Features first; the app says so when it is off. Its host updates the app between jobs, as on a Mac. Thanks to Tom Longhurst ([@thomhurst](https://github.com/thomhurst)) for asking ([#197](https://github.com/supercorp-ai/superci/issues/197)).
- **SuperCI for Linux**: the same app for GNOME and other Linux desktops (GTK 4 and libadwaita), with a tray icon where the desktop shows one. `superci-app` packages (`.deb` and `.rpm`, x64 and arm64) on each release carry `superci-host`.
- The host follows its app on every system: a service the app made stops when the app quits, at once with no job running, else after asking whether to quit when the jobs finish (taking no new ones) or to stop them; opening the app starts it again. A service made from the command line is left running. `superci-host service retrieve` says whether there is one and whose, and `superci-host service delete --end-jobs` ends the jobs running too.
- `superci-host` for Windows (`superci-host-windows-x64.exe` on the release, carrying OpenVMM): `superci-host service create` makes a task of yours in Task Scheduler, run at sign-in with no window and started again a minute after it fails. Jobs run on when the service stops or updates, as on Linux and Mac.
- The dashboard has a new design. It follows your system's light or dark look and uses Inter, bundled. The side rail groups Overview, Runs and Usage, then Repositories, Workflows, Routing and Providers; on a narrow screen it becomes icons, and every page fits a phone.
- Usage: machine time, median wait and estimated spend over a period, by provider or by repository, with what each provider bills (included minutes, metered use) and how much less it came to than GitHub's runners.
- Search (⌘K or `/`) finds a page, a queue, a provider, or one of the latest runs and jobs, by its name.
- Overview's charts are linked: pointing at a bar shows that hour or day's figures in each chart.
- Routing shows one queue at a time: its label, the runner a job would take now and why, and its runners in order. Changing the order asks you to review where jobs would move before it is saved.
- Providers lists each AWS account once, its spot and on-demand runners together ("2–4 CPU · spot + on-demand"). Your computers has a page of its own: each computer with its state and what it keeps, its menu (room, Clear caches, Remove), computers waiting for approval, and **Add computer**: the Mac, Windows or Linux app to download (Linux as a `.deb` or `.rpm`), joined with a click, or two lines for a Linux server.
- Each release in the changelog has a one-line title, shown in the dashboard's Changelog and on each GitHub release.
- The Mac app has a new menu and one window (This Mac, Recent jobs, Resources, Images and cache, Workspaces, General). With updates turned off, **Update Now** updates it once and leaves them off.
- The Mac, Windows and Linux apps have the dashboard's look: Inter (bundled with each), its light and dark surfaces as your system is set, soft-lined cards and ink buttons, blue only for what runs.
- SuperCI for Mac has an icon of its own (the mark on a blue tile) in Finder, the Dock and Applications, and says its copyright in Finder's Get Info.
- A run shows its number at GitHub beside its name, on its page and in the runs list.
- A finished job's log has **Tests**: what its whole log says of its tests (as `superci jobs retrieve --tests`), in the log's place: who ran them, how many passed, failed, were skipped or flaky, and each failure with its file and error.
- Workflows has **No runs**: each repository's workflow files on its default branch that ran no job here, each opening Set up workflow for its repository. **Check YAML** takes a pasted workflow file and shows how each job routes (routed, not routed, left as it is) and why, with the lines that route it marked to copy, as `superci workflows list` and `update` do in a checkout; the file stays on your computer. Set up workflow is for a repository and a job picked (the jobs it ran, by their key), and says when a queue takes no jobs from that repository.
- Changelog filters: **Pending** (what your control plane does not have yet) and **Permissions** (each release that first asked for one, with why). The AWS, Cloudflare and Modal pages have **Add account** (Modal: **Add workspace**).
- Settings' Workspaces has **Join**, for a CI a teammate set up: name it on this computer, sign in to the account its control plane is in, and pick it there. No invitation is needed; this computer gets a key of its own, which `superci keys list` shows and `superci keys delete` takes out.
- A further account's jobs are named by their provider and its word (AWS spot · aws-two), with its provider's logo, where only the word was shown.
- Pages that say one thing (a link that has expired, a tab not connected to your dashboard) have the new look and say what to do; a tab not connected offers `superci dashboard` to copy.
- `superci limits update --max-cpu` refuses a number it cannot be (from 1 to 192 CPUs) or a word. `--max-cpu=0`, `500` or `lots` was taken as no largest machine (the standard 32) while said as set.
- `superci public_repos delete` takes a repository off whatever the case of its name, as GitHub takes names and as it is added. `Acme/App` did not take off `acme/app`, and said nothing.
- A run's workflow is its own: a run whose first job came from a called workflow (`uses: ./.github/workflows/build.yml`) was named by that file.
- On your own computers, a job can keep a tool version it downloads, as on GitHub's runners: `actions/setup-go` asked for a Go the image does not have failed with `EACCES` on `/opt/hostedtoolcache/go`. The tool cache and each tool's folder belong to the runner now.
- x64 jobs on a Mac build for any target the job adds to its Rust toolchain (`wasm32-unknown-unknown`, `x86_64-unknown-linux-musl`): only x64 and arm64 builds found their standard library, `wasm-pack` said the target was not found.
- Jobs on a Mac read their image disk through the Mac's cache. Now and then a Linux job read a block of it wrongly (`EXT4-fs error … iget: checksum invalid` in its log, a file there whole on the disk), and the build or install that read it failed. [Lima](https://github.com/lima-vm/lima/pull/2026) and [UTM](https://github.com/utmapp/UTM/pull/5919) made the same change against the same corruption.
- A matrix leg on a machine started for another leg is no longer ended under it. When a leg waiting for room began on another leg's machine while a machine for it was being started, that new machine stayed in its record; GitHub gave the new machine another leg, and when the first leg ended, SuperCI ended the new machine with it. The other leg stopped mid-step, then failed with "The runner has received a shutdown signal". Now the leg's record keeps the machine it runs on, and the one started for it is ended before GitHub can give it anything; so AWS taking that spot machine back is also said in the leg's log, and the leg is run again ([#200](https://github.com/supercorp-ai/superci/issues/200), reported by [@douglaspontua](https://github.com/douglaspontua)).
- A job whose runner another waiting job took gets a machine of its own again, also when that other job was being tried for room at that moment. The machine still to come for the other job was given to it, but it was let go once the other job ended there, or lost to the try writing it as waiting, and the first job stayed queued at GitHub with none coming.
- x64 jobs on a Mac: `rustc --print sysroot` says the x64 toolchain's, as on GitHub's runner, so a tool that starts that toolchain's `rustdoc` or `rustc` itself (doc tests run by a coverage tool, `wasm-pack`) builds for x86_64 too. It said the arm64 compiler's, and such a tool's doc tests failed with `couldn't find crate … with expected target triple aarch64-unknown-linux-gnu`.
- x64 jobs on a Mac keep running x64 programs when the job empties the VM's binfmt_misc, as a privileged container booting systemd does (Docker's `--privileged` with systemd, or a binfmt tool): every program then failed with `Exec format error`. Rosetta's and the twins' entries are put back within a tenth of a second.

## 0.26.0 — 2026-12-19

Jobs go only to the runners in your order, and no job loses its machine to the sweep

- Jobs go only to the runners in the order. A cloud connected but not in a CI's saved order used to be taken at its end all the same (shown there by the dashboard and `superci runners list`); now it is written into the saved order once, so the order shown and the one jobs follow are the same, and one taken out of the order stays out even while it is connected. Updating changes no job's place: each CI's order is saved as it was shown, at its next settings change or job.
- Where a queue's runners include a runner service (Blacksmith, GitHub's own, …), each place that offers its label offers the route job alone, never `runs-on` with the label (which would keep its jobs from the service): Routing's queue cards and each queue's page (a step, "Add a route job to your workflows", whose button shows the route job to copy), Workflows (its first step, the label picker and the default machine), Overview and the jobs card before any job, the labels row, the coding agent's prompt, and `superci runners list`, `queues retrieve`, `machine retrieve`, `labels create` and `workflows list|update` (the last where no workflow has a route job yet). `runs-on` with the label alone still runs a job on your clouds and computers only, as before.
- GitHub's logo shows on the dark theme (its mark was black on black).
- A machine GitHub gives a job a moment before the sweep ends it keeps running that job. The sweep ends a machine that has begun nothing once its own job has gone to another runner, after asking GitHub whether its runner is busy; GitHub could give that runner another waiting job right after it answered, and the job then stopped as its machine was ended. Now the sweep takes the runner back from GitHub first, which GitHub refuses while the runner is running a job, and ends the machine only once it has.
- A machine whose runner took a job SuperCI was not told of yet keeps running it. When a job's machine had waited minutes and GitHub still had that job queued, the sweep took it for a machine that never started and started another; its runner could be running another job by then, its beginning not told yet, and that job stopped as the machine was ended. The runner is now taken back from GitHub first here too, and when GitHub names the runner a job runs on, that runner's machine is known busy with it.
- No machine is started again for a job that has already begun or ended. A beginning told late or twice (GitHub sends a job's events in no set order) could start a new machine for a job that was over, and that machine waited until the job time limit.
- Jobs that ran on each other's machines are listed once each, as they ended. A job could be listed twice (on the machine that ran it, and on its own record), another left out, or one that passed shown as failed, "Its machine never started the job"; a job cancelled while another ran on its machine is listed as cancelled. A job's end that comes before its queued event is kept, and starts no machine.
- Jobs on Modal get as many cores as the CPUs they ask for, where they got half: a `superci` job (2 CPUs) gets 2 cores, not 1, and a `superci/cpu=4` job 4, not 2. They run faster and cost about 1.4× as much an hour (the memory is the same). Updating a control plane with Modal runners asks for this to be approved first (a button on the dashboard, `superci planes update --confirm` in a terminal; `--dry-run` says so). For the old size, ask for half the CPUs with the same memory (`superci/cpu=1/ram=8`). A CPU is now what a job sees (`nproc`) on every row.
- GitLab's compute minutes counted as GitLab counts them: a job's running seconds over 60, times its cost factor, with no rounding up per job (its documentation's formula; it was taken as whole minutes). What GitLab's own runners would have charged is now that much lower for short jobs.
- Each week a check reads every provider's pages again: that they answer, that the words the registry quotes from them (prices, limits) are still there, and that none was read over 120 days ago. A change fails the run with the pages to read again.
- A month's bill for each account, estimated: its machines at this month's pace so far, and its plan's own fee once the plan is said (`superci accounts update cloudflare --plan=workers-paid`; the plans are its provider's file's). Shown by `superci accounts update` and `superci usage retrieve --period=month`; nothing is routed by it.
- Each provider SuperCI sends jobs to has a folder in the repository (`providers/<id>/`): what it offers (one size by its label, or sizes to choose from), its prices by what they count (a machine's minutes, CPUs, memory, disk, GPUs, data sent), its billing rule, free amount and limits, each dated and with where it was read, and its logo. SuperCI is built with them. A price change is a new dated row, so a job is counted at the prices of its day; a price may hold for a region, plan, public or private repositories, or accounts made before a day.
- Providers' prices, sizes, free amounts and limits read again from their pages (2026-12-18). Groundbox's prices from 2026-12-01, with the earlier ones for teams made before then until 2027-03-01; Namespace counted by its unit minutes ($0.0015 each, $0.001 on Team and Business plans), so its default 4-CPU, 16 GB runner is $0.012 a minute, not $0.004; Celesto's longest job is 2 hours and Namespace's 3 hours on its Developer plan; Monk CI's 8-CPU runner has 31 GB; GitHub's included usage is in dollars by plan ($12, $18, $300), the same minutes as before; GitHub's 96-CPU Windows runner, Windows on Arm and larger macOS runners, GitLab's Arm, GPU, macOS and Windows runners, and Modal's A100 80 GB, RTX PRO 6000 and B300 GPUs are priced.
- Machines newly listed (Blacksmith's, Avrea's and Namespace's Windows and macOS runners, Groundbox's and Avrea's Arm runners, larger sizes, Ubuntu 26.04 and 22.04 labels) are counted and priced when a job names their label; SuperCI does not pick them for a size asked, so no job moves.
- A runner service's minutes and cost are counted as it bills them. Groundbox and Avrea bill by the second, and Namespace by the minute with 15 seconds past each minute free; a job of 70 seconds was counted as 2 minutes on each, where Groundbox and Avrea bill 70 seconds and Namespace 1 minute. Others say nothing of it, and are still counted in whole minutes.
- Auto, a queue's choice beside following the order: of the runners its order allows, a job goes where it would come to least, its machine's cost and its minutes (to start, and its slower runs) at what a minute of waiting is worth (unless set, $0.05). With nothing known of a job, the order. Each job says why. Set on a queue's page, or `superci queues update NAME --placement=auto --minute-usd=0.05`. A queue not on Auto says what Auto would have done with its jobs this month (how many it would have run elsewhere, and the money and minutes). A job with time to spare takes the cheapest row that ends in time: each workflow's runs teach which jobs a run waits for (when each starts after its run begins, how long it takes), and its other jobs running now; runner services' free minutes count by how fast the month uses them; route jobs know each listed job by the name GitHub gives it. Auto's estimate is checked as each job ends (shown on its page); a job whose estimates missed by more than half more often than not lately follows the order until they hold again.
- A job's page, and `superci jobs retrieve`, say what it would take on each row of its queue: how long it would run, what it would cost, when it would start, whether its memory fits, and why ("1m 40s, $0.013 · from 6 runs on GitHub; here 2.0× faster from 3 jobs on both"). Each job that ends teaches them, runs from a computer's too: its time on its row, and how its rows compare. Where its own runs say nothing, the benchmarks built into the release do, then the machines' CPUs. Shown only: where a job runs still follows the order.
- AWS's machines have standard prices in its folder (us-east-1: on demand from AWS's price list, spot a reading to start from; Windows with its licence), for an estimate before a job's own spot price is read, or when it cannot be; a price may hold for spot or on-demand capacity. GitHub's standard runners in public repositories cost nothing, as rows of their own.
- A job waiting for room that GitHub gives to another job's runner, and that ends before GitHub says it began, no longer leaves that other job queued with no machine: it takes the runner's machine as it ends, and the other job gets one of its own.
- On Cloudflare, `/` and the runner's home are no longer writable by other users (Cloudflare's `/` belonged to a user the image lacks, and the home was open to all). Tools that refuse a cache under such folders (SWC, as in Vue's build) work as on GitHub's runners.
- SuperCI's own rows are in the benchmarks: AWS spot at 4 CPUs measured 1.26× GitHub's 4-vCPU runner (18 s median wait), so a job's runs elsewhere carry to AWS by that rather than by CPUs alone.
- Provider files say what a unit of a CPU meter is (`cpu_units`: the CPUs a job sees for it, what the provider calls it, threads per physical core) and an offering's processor (model, threads per core), each with its source; measured where providers don't say. The benchmarks record each run's processor and threads per core. AWS's families say their threads per core there too (AWS's own table), which spot picking reads; no pick changes.
- Auto prices a busy computer: a computer is free, but taking its room can make the run's next jobs wait. Each such minute counts at the queue's minute price, and the job's note says it ("busy: $0.12 of its run's waiting"). A computer with room left for them is free as before.
- superci-host: a disk of the previous image, which no new job boots, is removed before a new disk is made. It used to stay until the new disk was made, and it could fill the computer so the new disk never was and no job fitted. A computer with too little disk for a job now says so in its notes (the Mac app's menu), not only in its log.
- superci-host makes a job image it could not make again by itself, after 5 minutes, then waits twice as long each time it fails again, up to an hour. A computer that could not reach its image's registry for a moment (a name not looked up) used to take no jobs until it was started again.
- Benchmarks of SuperCI's own rows: Modal at 4 CPUs is 0.81× GitHub's 4-CPU runner, with a 7.5 s wait; Cloudflare is 0.94× (7 s wait). Estimates carry to these rows by them. Cloudflare's runner image has no C compiler while GitHub's full image isn't published for it, so jobs that compile native code fail there.
- Each release attaches `providers.json`: the provider registry in one file (every provider with its logo, the currencies and the benchmarks), for the site and anyone who prices CI jobs.
- GitHub's full image for Cloudflare's jobs can be read from a container registry: its address is the index's blob (`https://ghcr.io/v2/<repository>/blobs/sha256:<checksum>`), every other file the blob of its own checksum, with a token for what anyone may read taken where the registry says. It is now made each day from the same copy of GitHub's runner image own computers run (`ghcr.io/supercorp-ai/superci-image`), as one squashfs file in pieces with the files the usual tools open first kept together, so a job fetches them at once. A tag can be the address: `https://ghcr.io/v2/supercorp-ai/superci-image/manifests/full-ubuntu26` (or `full-ubuntu24`) follows each day's copy; each job reads which image the tag names as it starts and is pinned to it. No bucket of ours holds it, and the October image (made from a lookalike of GitHub's image) is no longer used.
- Providers coming are in the registry too (`"status": "coming"`): 36 clouds, runner services and code hosts, each with its website, logo and what SuperCI will do there. The dashboard's "Soon" rows read them, and the site's upcoming providers will; SuperCI never sends them a job.
- Prices of three coming runner services, read from their own pages on 2026-12-18: Depot (Linux, Windows and macOS; 2,000 or 20,000 minutes in its plans), WarpBuild (Linux, Arm, Windows and macOS; $0.002 a minute on your own cloud) and Ubicloud (Standard and Premium; a $2.50 credit a month). SuperCI still sends them no job; the site's compare pages read them.
- The provider registry keeps everything a provider charges, not only its machines' prices: the plans it sells, fixed fees (a plan's, seats, licences tiered by use, add-ons, slots, resources, minimums; monthly or yearly), packs and top-ups, discounts, tiered and capped prices, prices for many (a million requests), storage, requests and other meters, use within or beyond a plan, self-hosted platform fees, and more ways to round, reset and limit. It also keeps multipliers (regions, non-preemptible, open-source projects), spend limits and alerts, operations of each kind, sizes and classes by name, GiB meters, per-day and per-week amounts, surcharges, blocks, amounts per seat or per machine, and limits by name. Every provider's file, live and coming, now holds its plans, fees, add-ons, storage, packs and programmes, read from its own pages on 2026-12-18. SuperCI's own estimates still read only what they price jobs by; AWS's free 100 GB sent a month is now among them. Euro prices count at the ECB's rate.
- GitHub's runners count against a plan's included usage by their price, as GitHub now bills it in dollars: a Windows minute as 1.67 Linux minutes ($0.010 against $0.006) and a macOS minute as 10.33 ($0.062), not the old 2 and 10. Its standard Windows runner has 8 GB in private repositories, as its page says, not 7.
- superci-host makes one disk at a time: a newer image arriving while a disk was still being made started a second builder VM on the same disk, and the second failed ("already locked").

Thanks to [@jayjain-splink](https://github.com/jayjain-splink), who found machines ended under running jobs, machines left idle for hours, and jobs listed twice, and sent what we needed to trace them.

## 0.25.3 — 2026-12-17

Your computers say how far a big layer's download is, and keep it through a restart

- On a computer, a big layer's download says how far it is: the Mac app's menu read "layer 1 of 22 (4356 MB)" for the whole of a 4 GB download. It now goes on to "layer 1 of 22, 1280 of 4356 MB".
- A layer a computer was downloading when its host restarted (an update, or changed settings) is no longer spoiled: the download the old host left running went on writing to the same file as the new one, and the layer failed its digest check ("came as sha256:…"), so no x64 jobs until the next restart. One download writes a layer at a time; the other waits and takes it.
- The Mac app's menu and settings count Linux jobs as the control plane does: a Mac's Linux VMs give back the memory their jobs don't use, so a job is counted at half its memory until its runs say their peak. A Mac with 16 GB for jobs showed "1 public" and takes two.
- On your computers, a job's **Machine** group in **Set up job** names the computer that ran it, as it joined: `MacBook Pro (8), 4 CPU, 16 GB` where it said `your computer, 4 CPU, 16 GB`. With several computers in a CI, a slow job's log now says which one it was. Anyone who can read the job's log sees the name. Thanks @nathanpalmer for making the case ([#122](https://github.com/supercorp-ai/superci/issues/122)).

## 0.25.2 — 2026-12-17

Jobs use UTF-8 as on GitHub's runners, and can start VMs of their own

- Jobs read and write text as UTF-8 by default, as on GitHub's runners (`LANG=C.UTF-8`): on your computers' Linux VMs, Cloudflare and Modal a job started with no locale, so Ruby, Python and others read files as ASCII, and a Ruby regular expression on UTF-8 text failed with `ArgumentError`. AWS already had it. A step's own `LANG` or `LC_ALL` still wins. Thanks @nathanpalmer for finding it and writing the fix for computers ([#162](https://github.com/supercorp-ai/superci/issues/162)).
- After a job is re-run, downloading an artifact gets the one GitHub's client asked for. Two artifacts of one name could then be in a run, and the copy SuperCI keeps near your machines was given for either, so the download failed its digest check. Now the copy is given only to a request for the job that made it; anything else gets GitHub's. Thanks @nathanpalmer for tracing it and writing the fix ([#163](https://github.com/supercorp-ai/superci/issues/163)).
- A job that starts VMs of its own (Android's emulator, Firecracker, QEMU with KVM) asks for a machine that lets it with `nested-virt=true` in its label: `runs-on: superci/nested-virt=true`. Such a job goes only to Cloudflare, GitHub's x64 Linux runners, or a computer that says its jobs have it (Linux with nested KVM, a Mac with M3 or newer on macOS 15 or later); never to AWS or Modal, whose machines have none. Jobs without the key go where they went. `superci workflows list` and `update` say which jobs plainly start VMs (`/dev/kvm` in a step, Android's emulator action, QEMU with `-enable-kvm`) and the label to give them, and a job's **Machine** group in **Set up job** says when its machine has no nested virtualization.
- On Cloudflare, `/dev/kvm` is open to the runner user, as on GitHub's runners: it was root's alone.
- On Modal, `sudo` works: a job runs as root there, and GitHub's runner image lets only the sudo group use sudo, so `sudo apt-get install …` failed with "root is not in the sudoers file". A job's **Machine** group also says Modal runs no Docker; a job that runs Docker itself needs `provider=aws` or `provider=cloudflare`.

## 0.25.1 — 2026-12-17

Jobs waiting for an environment's reviewers hold no machine, and AWS control planes scale

- A job that GitHub holds back from every runner (an environment's required reviewers, or its wait timer) waits with no machine and gets one once GitHub queues it. Before, the machine started for it was ended as unused after its runner waited, and the job was marked failed and never started again, though GitHub ran it once approved. GitHub's note that it holds the job ends a machine already up for it at once, not at the next look. Thanks @ag-andesite for finding it and writing the fix ([#118](https://github.com/supercorp-ai/superci/issues/118)).
- An AWS control plane spreads its jobs over sixteen partitions of its table. All were in one, which DynamoDB serves at most 3,000 reads a second: every webhook and sweep reads each live job, so with many short jobs at once (a pull request's checks across a stack of them) reads were throttled and jobs waited. Jobs already kept are read where they are and moved a few hundred at each sweep. A control plane rolled back to an earlier version does not see the jobs kept in the new partitions until it is updated again. Each webhook also reads the live jobs once, where a launch read them up to four times. Thanks @ag-andesite for tracing the throttling and writing the shards ([#119](https://github.com/supercorp-ai/superci/issues/119)).
- A GitHub job's **Set up job** log says where SuperCI ran it, in a **Machine** group as GitHub's own runners have: `AWS c7i.xlarge, us-east-1`, `Cloudflare, 4 CPU, 12 GB`, `Modal, 2 CPU, 8 GB`, `Modal Functions` or `your computer, 4 CPU, 16 GB` (never the computer's name), and the CPU the job sees. Thanks @nathanpalmer, who wrote it ([#122](https://github.com/supercorp-ai/superci/issues/122)).
- A Mac runs more jobs at once. Its Linux VMs give back the memory their jobs do not use, and a job whose earlier runs never said how much they used is now counted at half the memory it asks for (8 GB of GitHub's 16), not all of it; what each VM really keeps is in the Mac's next report, and a Mac short of memory still takes no further job. Each job still sees all 16 GB. A route job counts jobs on your computers the same way, so it sends two jobs to a Mac with 16 GB for SuperCI, where it sent one.
- A computer making an image's disk no longer waits on Ubuntu's archive without end. Where the image has no `depmod` to index GitHub's kernel modules, SuperCI installs Ubuntu's `kmod` into it, and an archive that answered slowly or not at all held the disk, and every job on that computer, until it did. Now that install has 2 minutes (packages an image asks for have 10), and the disk is made without the index if the archive does not answer in time.

## 0.25.0 — 2026-12-17

A Mac with Apple silicon runs x64 Linux jobs too

- A Mac with Apple silicon can take x64 Linux jobs too, as GitHub's `ubuntu-latest` runs them: turn on "x64 Linux jobs too" in SuperCI for Mac's settings (`superci-host serve --x64-jobs=true`). The Mac makes a second disk from the image's x64 build and boots those jobs with Apple's Rosetta, so they see an x64 machine (`uname -m`, `dpkg --print-architecture`, `RUNNER_ARCH`) with the image's x64 tools. Short-lived tools and compilers run as arm64 builds at the same versions (the image's *twins*, made by SuperCI's image build with each image and pulled with it): coreutils, bash, git, make, tar, gcc and binutils, Rust's rustc (which still builds for x86_64) and Go. A Rust build or a C project's `make` runs about as fast as on GitHub's x64 runner, often faster; what stays on Rosetta (Node, Python, Java, Docker's containers) runs at about Rosetta's speed. The second disk is larger than the first (about 55 GB for the full image). Only x64 jobs go there; a Mac without the setting takes none, as before. Docker works in x64 jobs, service containers too, and Ubuntu 26.04 containers' `tar` works there although Rosetta lacks the system call it uses (`openat2`).
- Ubuntu 24.04 images (`--image=full24`) get their disk made on your own computers. GitHub's 24.04 kernel keeps its modules under `/lib/modules` in Ubuntu's packages, where SuperCI did not look, so the disk was not made ("has not all of kernel/fs/overlayfs/overlay.ko.zst").
- Your own computers get an image's layers on slower internet. Each layer is fetched in parts of 64 MB, and one cut off midway goes on from where it stopped. Before, a layer had 5 minutes to arrive whole and started over on each try, so the full image's 4.2 GB layer never came under about 14 MB/s.
- `localhost` in a job on your own computers is always the job's own VM. The VM now has an `/etc/hosts`, as GitHub's runners do. Before, the VM's name (`localhost`) was added to it as 127.0.1.1, where nothing listens, so a server a job started on localhost was unreachable ("Connection refused").
- A job on your own computers whose script is bigger than 256 KB runs. Before, the VM got only the first 256 KB of its setup and started no job ("no job: no config").
- A computer that could not make an image's disk for want of room makes it as soon as more is free than it said. Before, room freed before it looked again was not counted, and it waited for still more.

## 0.24.0 — 2026-12-15

Linux jobs on your computers boot GitHub's own kernel and image

- Linux jobs on your own computers boot GitHub's own kernel: Ubuntu's linux-azure build that GitHub's hosted runners boot for the same Ubuntu release (7.0 today), with its full set of modules, instead of a kernel of SuperCI's. Each computer fetches it from Launchpad, or Ubuntu's archive when Launchpad does not answer, and checks it against the SHA-256 SuperCI pins. KVM is there inside the job where the computer allows nested VMs (Linux with KVM's nesting on, Macs with M3 and later), as on GitHub's runners. The first job after updating waits while each computer makes its image's disk again (about as long as when it was first made). Disks an earlier version made are removed first, except one a running job uses, so a computer with less free room than a second disk still updates.
- The full image is now SuperCI's own copy of GitHub's runner image: `ghcr.io/supercorp-ai/superci-image:ubuntu26` (`full24`: `:ubuntu24`), public, with the same tools as GitHub's `ubuntu-latest`. It boots with systemd as GitHub's runner does: the job is a unit of its own, Docker and service containers are started by systemd, and GitHub's limits and settings apply. Its disk is about 32 GB on a Mac. Any image that says so (`dev.superci.boot=systemd`) boots the same way. Its AppArmor profiles are compiled once, when the computer makes the image's disk, instead of at each boot (1 s on a Mac, up to 10 s on a busy Linux machine, before the job could start).
- Arm jobs on a Mac start with the right time. Before, a VM's clock could start in 1970, and `apt-get update` refused Ubuntu's package lists as "not valid yet".
- On your own computers a job waits for Docker as it begins (in the runner's job-started hook) when Docker is not up yet, so a job whose first step is a service container no longer fails seconds in. It goes on after 30 s with a warning if Docker never answers. Thanks @nathanpalmer ([#108](https://github.com/supercorp-ai/superci/issues/108)).
- Each job's page and `superci jobs retrieve` say where its time went: how long it waited to start, and what it read and wrote from caches and artifacts, where, and how fast ("It read 378 MB from this computer's disk in 1.5 s"). Every ended job leaves a record for 30 days, whatever ran it.
- Linux jobs on a Mac give back memory they do not use, so more jobs fit at once. Each job's peak memory is shown on its page and in `superci jobs retrieve` ("It used at most 3.1 GB of memory").
- A job refused because its public repository is not allowed has an **Allow owner/repo** button on its page, which comes back to the job. A fork's pull request is never allowed, and its page has none.
- Graviton5 machines on AWS (`c9g`, `m9g`, `r9g`, and `c9gd`, `m9gd`, `r9gd` with a local disk) when a label names them (`superci/family=m9g`). They are not among the defaults yet.
- When AWS refuses your sign-in for developer tools (no SignInLocalDevelopmentAccess), SuperCI gives a short note to send whoever runs the AWS account.
- A GitHub App made from now on links to superci.dev and says what it is, for an organization's owners reading its Apps.
- The Control plane page no longer shows "Request has expired" for a moment when your AWS sign-in has just ended; it shows the role as still being checked.

## 0.23.9 — 2026-12-14

A job's artifacts are kept where it ran, for the run's next jobs

- A job's artifacts are also kept where the job ran: on the computer's disk, or in the region's bucket on AWS. Later jobs of the same run there read that copy instead of downloading from GitHub (a 377 MB artifact in 1–4 s instead of 58–169 s; 400 MB in 1–4 s on AWS). Uploads still go to GitHub first, and GitHub's answer is the one the job gets. A copy is given only while GitHub still has the artifact, every piece of it is there, and the job runs in the copy's own region; otherwise the job downloads from GitHub, and a piece that cannot be read sends it to GitHub too.
- `upload-artifact`'s `overwrite: true` no longer fails now and then with "already exists". GitHub lists a just-finished artifact a moment late, and on a re-run its delete sometimes takes another attempt's artifact of the same name; SuperCI lists the artifact itself until GitHub does, and deletes and asks again when refused right after its own delete.
- Your own computers keep caches and artifacts in up to half their free disk, always leaving 30 GB free, shared by every CI on the computer (before: 20 GB per CI). `--cache-gb` sets a limit, and SuperCI for Mac has a "Caches and artifacts" setting.

## 0.23.8 — 2026-12-13

The relay is now the route job

- The relay is now the route job: `uses: supercorp-ai/superci/.github/workflows/route.yml@v0`, the same `jobs:` list and the same `runs-on` output. Its runner label ends in `/route`. If you added `relay.yml` since 0.23.7, change that one line and run `superci planes update`. `relay.yml` is gone.

## 0.23.7 — 2026-12-13

Runner services take jobs through a relay job in the workflow

- Runner services (GitHub's own machines, Blacksmith and others) take jobs through the workflow's relay: a job `superci:` with `uses: supercorp-ai/superci/.github/workflows/relay.yml@v0` and `with: { jobs: … }`, a line per job with its label (`test: superci/cpu=8`, or `e2e: { runs-on: superci/cpu=4, count: 3 }` for a matrix's legs), and each job's `runs-on: ${{ fromJSON(needs.superci.outputs.runs-on).test }}`. The control plane answers the relay itself, with no machine, no minutes and no access to your code, and places the jobs one after another by the order, each where there is room after the ones before it: a runner service's own label, so the job starts there directly, or SuperCI's label, for your clouds and computers. Each runner service's page shows the lines to add.
- A job that names SuperCI's label itself (`runs-on: superci`) runs on your clouds and computers only. CI jobs no longer go through the carrier: list a job in the workflow's relay for it to reach a runner service.
- A relay with a label that can never run, or a list that is not one, fails, saying why on the run's page, and the jobs after it are skipped.
- Spot launches throttled by AWS (RequestLimitExceeded) wait on spot for up to a minute, in growing waits spread across jobs, before going to on-demand. Before, they went to on-demand after about ten seconds. Thanks @jayjain-splink ([#64](https://github.com/supercorp-ai/superci/issues/64)).
- The carrier is for runs from a computer only (`superci runs create`). Its file `.github/workflows/superci.yml` is now a short stub: the control plane sends the script that runs the job, so carrier fixes ship with `superci planes update`. Run `superci repositories update` in each repository with the carrier and commit the file once more. It rewrites an older SuperCI carrier and leaves your own files alone. Old carrier files keep working.
- A carrier whose job GitHub gave to another runner ends green and says no job came.

## 0.23.6 — 2026-12-12

SuperCI for Mac shows its jobs and updates itself; limits for all jobs together

- SuperCI for Mac shows the app and host versions, available jobs and recent jobs with their logs. New Linux jobs link to their assigned GitHub run when the runner records it.
- Set CPU, memory and disk limits for all jobs together. Saving enables GitHub’s standard Linux sizes for public and private jobs. Existing settings stay in effect until you save.
- The Mac host can update a signed, user-owned copy of SuperCI in Applications and keep the previous app for rollback. Reopen the app to use the new version. Turn this off in Settings.
- SuperCI gives a computer finishing a job one more check before moving on. Between eligible computers with comparable job history it prefers the faster one. The order of runners stays the same.
- The job list explains when computers had no room. Carriers show that the assigned job runs on the same machine and where to follow it in GitHub Actions.

## 0.23.5 — 2026-12-12

Carriers start on the run's branch, and Linux jobs on Macs run as on GitHub

- If you use the carrier, commit `.github/workflows/superci.yml` on the default branch and each branch that uses it before updating. `superci repositories update` adds missing files locally and leaves existing files alone. Keep the old carrier branch for rollback.
- Carriers start on the run’s branch. An unpushed local branch can use its parent on GitHub when Git still has the branch history. Without a carrier, SuperCI tries the next runner in the queue.
- When GitHub returns a carrier run ID, SuperCI waits for that run to finish or its registration to expire before requesting another machine.
- GitHub Actions shows the requested label and machine on carriers. The runner log names the job GitHub assigned. The Mac app also uses the assigned job name once the runner announces it.
- Linux jobs on Macs get a writable workspace and temporary folder, DNS and support for more disk images. The VM cleans up orphaned processes.
- GitHub Actions jobs start again on your computers with the Slim Ubuntu 26.04 image. Its disk now includes the ICU library the runner needs.
- The Jobs page and `superci jobs list` clear the computer's name when a job moves to another runner after a failed start.
- Host updates keep the previous executable and restore it if the operating system cannot start the new one.
- Cloudflare updates stop before uploading if the Worker’s control plane ID cannot be verified.
- `superci planes update` confirms the new version is running before reporting success.

## 0.23.3 — 2026-12-10

GitHub's own machines give jobs Ubuntu 26.04, and public repositories use their minutes

- GitHub's own machines give a job that names no Ubuntu 26.04, as GitHub's `ubuntu-latest` has since 2026-11-19 (it was 24.04 there, while SuperCI's own machines gave 26.04); `ubuntu-26.04` is one of GitHub's machines now.
- `superci workflows update` keeps a version of Ubuntu a job names: `ubuntu-26.04` becomes `superci/image=ubuntu26` (it was left as it was), `ubuntu-24.04` `superci/image=ubuntu24` (it was plain `superci`, which is 26.04 now).
- A public repository allowed in Settings, in an organization whose runner group does not allow public repositories (GitHub's default), is said before any job comes: a line on every dashboard page and in `superci status`, with GitHub's page to allow them. Such a job is no longer given a machine that GitHub never hands it to: it ends at once, saying why.
- A runner service's Carriers list puts the repositories with the carrier first, then those whose jobs ask for SuperCI without it (marked "Needs the carrier"); past eight, the rest are folded away behind a search.
- GitHub's own minutes are read from its billing every five minutes once they are within a fifth of the plan's (it was every hour), and at once after the control plane is updated.
- A public repository's jobs go on to GitHub's own machines when the organization's included minutes are used up (they were passed over, though GitHub counts none of a public repository's minutes).
- A run's jobs that come at once all go to your computers while they have room: one whose room another job took a moment before is offered again (it went on to the next row in the order, so a run of ten put one or two on a Mac with room for twelve).
- Your computers run Ubuntu 26.04 jobs, as GitHub's `ubuntu-latest` is (`superci-host --image=full24` or `slim24` keeps 24.04), and each says which it has: a job naming `image=ubuntu26` or `ubuntu24` goes to a computer that has it (any computer was taken to have both). A computer on a superci-host from before is taken as 24.04.
- `superci jobs list` and the dashboard's Jobs page list a machine that took another job of its run (GitHub gives a waiting job to any runner with its label) as the job it ran, as the latest jobs were already.
- A carried job costs nothing in the dashboard's spend when it is free: on GitHub's own machines for a public repository, or within a runner service's free minutes (it was at the runner service's price either way).
- The dashboard's Add on GitHub, with several workspaces on the computer, opens GitHub's page to commit the carrier (it opened a page asking which workspace, with no way on).

## 0.23.2 — 2026-12-10

GitHub's included minutes count private repositories only; carriers on provider pages

- A carried job runs on the runner service's own runner (its hooks and cache with it) also where that runner is the machine's home folder, as on some of Blacksmith's: the carrier no longer copies its own copy. 0.23.1 ran those jobs on GitHub's runner release instead. Run `superci repositories update` once more in each repository with a carrier.
- GitHub's included minutes count only private repositories' minutes, as GitHub's own do: an organization with busy public repositories no longer shows GitHub's row as used up.
- Your own computers, or a runner service such as GitHub's own machines, count as runners: Overview's set-up steps end, and `superci status` says jobs can run, without a cloud.
- Carriers moved to the page of each runner service that needs one (GitHub's own machines, Blacksmith and others) and off Repositories: each repository its App sees is listed, with the carrier or a button that opens GitHub's page to commit it, nothing typed. On Providers, such a service says in how many repositories its carrier is, or that it needs one.

## 0.23.1 — 2026-12-10

Carried jobs run on runner services whose folders are read-only

- A carried job no longer fails on a runner service's machine whose runner has read-only folders (Blacksmith's, at times): the carrier copies the runner with each folder's mode set last, and fetches GitHub's runner when the copy still fails. Run `superci repositories update` once more in each repository with a carrier (or commit it again from Repositories → Runner services).

## 0.23.0 — 2026-12-10

Each job is placed when it is queued, by who has room then

- Each job is placed when it is queued, by who has room right then: a row that cannot run its machine (your Mac's arm64 VMs for an x64 job), is busy or out of room passes it to the next, a runner service's machines among them. A runner service's are reached through the repository's carrier, started on its label (`superci.yml`); the `SUPERCI` variable is gone, so a run no longer keeps the place it was given when it started.
- `superci workflows update` writes each job as `runs-on: ${{ github.event.pull_request.head.repo.fork && 'ubuntu-latest' || 'superci' }}`: a fork's pull request runs on GitHub's own runners, never on yours, and every other job on SuperCI's label. `ubuntu-latest` becomes plain `superci` (GitHub's standard machine, no size written); lines 0.22.0 wrote are rewritten so.
- The carrier can be committed on the repository's default branch from GitHub's own page, filled in (Repositories → Runner services → Commit on GitHub and add), as well as pushed to its own branch with `superci repositories update`. A carried runner checks the job GitHub gives it in a queue that takes no fork's jobs, as SuperCI's own machines do, and ends when no job comes in 10 minutes.
- The GitHub App needs no Variables permission. Organization administration (read) is optional: with it, your plan and GitHub's minutes are read from GitHub; without it, the plan is taken as Free's (2,000 minutes). The Permissions card offers it once a runner service is in the order. The `SUPERCI` variables 0.22.0 wrote are deleted at the first sweep where the App still may.

## 0.22.0 — 2026-12-10

Runner services and your own computers are providers

- Runner services are providers, beside AWS, Cloudflare and Modal: GitHub's own machines, Blacksmith, Namespace, Groundbox, Monk CI, Celesto and Avrea. Connect one on Providers (Connect a provider → Add) or with `superci runners create blacksmith`: it goes at the end of the default queue, as a cloud does, and its card on Providers says whether its GitHub App is installed. Its jobs reach it through each repository's own variable, `SUPERCI`, that each job's `runs-on` reads by the job's workflow file and id (`ci.yml/jobs/test`), and SuperCI keeps up to date (only in the repositories that use SuperCI; Repositories → Runner services lists them with how many jobs each has routed, `superci repositories update --routed=false` keeps one out): `runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['ci.yml/jobs/test'] || 'superci/cpu=4' }}`. `superci workflows update` writes those lines for you (only those lines; GitHub's own labels become SuperCI's of the same size) and `superci workflows list` says how each job stands. See superci.dev/docs/free-minutes.
- A runner service gets jobs only within its free amount, counted as it counts it, per organization, from GitHub's record of every job on its labels (GitHub's own also from its billing), and only while what is left covers its running jobs; one whose jobs wait without starting is passed over. Its row in Routing and `superci runners list` say what is left. A queue with rules or pinned repositories never sends jobs to one.
- What a runner and a cloud account may spend in a month is one of three: free only, up to an amount, or no limit (its row's settings in Routing, an account's spending limit on its page; `--monthly-usd=N|free|none` on `superci runners update` and `superci accounts update`). Free only is a runner service's free minutes or credit, Cloudflare's included usage, Modal's credits; AWS has none to give. A runner service is free only unless set; set to an amount, it keeps taking jobs past its free minutes while what they cost past them (its own prices, from its pricing page) stays under it.
- Each runner service has a page of its own under Providers: its runner and the queues it is in, each organization's minutes and App, what it cost past its free amount, its machines and their prices, its spend, and removing it.
- Runs from a computer run on runner services' machines too, through a repository's carrier: `superci repositories update` pushes the branch `superci` with SuperCI's `superci.yml` (nothing else), with your own git login. `superci runs create --runners=api` keeps a run on your own clouds. Every service but Avrea takes carried jobs; Avrea, which refuses them by design, is passed over for runs from a computer.
- The GitHub App asks for Variables (write) and Organization administration (read) once a runner service is connected; the Permissions card says where. Update your control plane for these.
- Your own computer is a provider: a Linux computer with KVM (a Mac to follow) runs jobs, each in a fresh VM of its own that ends with it, with GitHub's full image (as AWS machines run). On it, `curl -fsSL https://superci.dev/install-host.sh | sh`, then `superci-host serve --plane=URL` shows a code to approve on Providers → Your own computer or with `superci hosts approve CODE`. It keeps only its own key (no cloud or GitHub sign-in) and only asks the control plane, over outgoing connections. `superci-host service create` starts it with the computer. Its runners are rows of Routing, put in order as any other: a job goes to one of its computers with room, else to the next runner.
- A job's VM reaches the internet and nothing else: not the computer, its network, or private and link-local addresses. Its cache (GitHub's, Turbo's, Nx's, Bazel's) is kept on the computer, scoped by the control plane as on every machine; Docker Hub's layers its jobs pull are kept there too, by digest. macOS jobs use their Mac's cache too. What a computer keeps is on its page and in `superci hosts retrieve`; `superci hosts update ID --clear-caches` empties its caches.
- `superci-host` moves to its control plane's version by itself (the release's file, taken only when signed with SuperCI's release key, which it carries), between jobs' starts: jobs running finish on the version they started on. `superci-host delete --confirm` takes a computer out of its CI and leaves nothing of it but the program. `superci hosts list|retrieve|approve|update|delete` manage computers from anywhere. Update your control plane for it.
- macOS jobs on a Mac of your own: `superci-host serve` on a Mac takes one at a time (`--macos-jobs=2` for two, Apple's limit; `0` for none) and makes their image on the Mac from Apple's own macOS (about 25 GB, once: downloaded, installed and set up by itself, with GitHub's runner and Xcode's Command Line Tools: git, clang, make), then runs each `superci/os=macos` job in a fresh macOS VM of its own, resumed from an already started macOS it keeps: its job starts in about 8 s. `superci hosts retrieve` says the room a Mac has for them. With too little room for their image (about 60 GB while it is made), it takes none, and its page says why; once there is room, the image is made by itself (no restart), and jobs of the other kind run meanwhile, as on a Mac with no room for the Linux image. Older macOS builds' images go once a newer one is made.
- SuperCI for Mac: a menu bar app for a Mac of your own (on a Mac, `curl -fsSL https://superci.dev/install-host.sh | sh` installs and opens it; "Open in SuperCI" on the dashboard's Your own computer page joins it). Its menu says what the Mac runs and its room, with Pause and Settings (jobs at once, a job's size, macOS jobs, Full or Slim image); quitting it leaves jobs running. `superci-host join` only joins, as the app does; on a computer that serves already (as from its command line before the app), the app takes that one on, its images kept, and a second `serve` of one folder waits for the first to end.
- One computer can serve several CIs (another company's, another GitHub organization's): `superci-host serve --plane=URL` (or `join`, or the app's "Add this Mac to another CI") for each, beside the serve running, which takes it on. Each CI's jobs, caches and Docker Hub layers are kept apart from the others' and each control plane is told only of its own; stops and cache clears reach only its own jobs. The computer moves to the newest version its control planes run. `superci-host delete --plane=URL --confirm` leaves one of them; with several joined and none named, it asks which.
- Linux jobs on your own computers run GitHub's full image, as AWS machines do. A disk too small for it is refused with the reason (never a smaller image in its place); `--image=slim` takes fewer tools in about 3 GB.
- An image being made says its step on the computers page, in `superci hosts retrieve` and in SuperCI for Mac: macOS's download and install by the percent, the Linux image's layers one by one.
- A computer that is off while jobs wait for it says so on its page and in `superci hosts retrieve` ("off · 2 jobs wait for it"); a job's page and lists name the computer it ran on. The computers page reads itself again (soon while a computer is on its way, to show its code and then its approval).
- Runs from a computer keep their artifacts from your own computers too: in the control plane's bucket, the job's VM sending them straight there.
- `npx @superci/host serve --plane=…` gets `superci-host` (from the release, checked by its signature, kept in `~/.superci/bin`) and runs it, where Node is at hand. Linux packages of `superci-host` (.deb, .rpm) on each release; `superci-host service create` makes its service run a copy in `~/.superci/bin` whenever the program is outside the home folder (a package's, Homebrew's), so it still moves to its control plane's version.
- A job whose spot machine AWS had in none of many pools asked at once says only the machine types it was refused: its note ended in "or" with nothing after it ("Not the first choice: AWS had no spot g4dn.xlarge in us-east-1a or").
- `superci jobs list` and `superci runs list` say where a job came from as `code_host` (github, gitlab or local), filtered as `--filter=code_host:gitlab`; it was `host`, which now means one of your own computers.
- A control plane on a newer version than this SuperCI names the SuperCI to update to by its version (`npx @superci/cli@0.22.0`). It said `@latest`, older still when the control plane runs a release candidate or one newer than npm's latest.
- From rc.2 and rc.3: the variable is each repository's and keyed by job as `FILE/jobs/ID`, not one organization variable keyed by label; `superci workflows update` (with `--repo=OWNER/NAME` where the checkout's origin is not GitHub's) writes rc.2's lines again. A computer serving several CIs no longer stops when one of them is left beside its serve.
- Stopping SuperCI (or deleting a control plane) deletes the `SUPERCI` variables it wrote in your repositories before its GitHub App is let go of, so their jobs no longer go to a runner service; one it could not delete is said, to delete by hand.
- A repository with more routed jobs than one variable holds (48 KB) says so on Routing's Runner services card: those past it run on their lines' fallback. Your own computers' page fits narrow windows: its install command wraps, and a computer's buttons go under its name.

## 0.21.1 — 2026-12-05

Queues: a job's label names where it goes, each queue with its own runners and rules

- Queues: a job's label names the queue it goes to (`runs-on: superci/queue=release`), and each queue has its runners in order, the machine a label leaves unsaid, its largest machine and longest job, its jobs at once, what it may spend in a month and a day, and who may use it. A label naming none (or `queue=default`) goes to the default queue: `standard`, your order and machine as they were, until you make another the default. `superci queues list|retrieve|create|update|delete`, and `--queue=NAME` on `superci runners list|create|order` and `superci machine retrieve|update` for a queue's runners and machine (without it, the default queue's, as these always were; a runner made with it goes into that queue alone), and on the dashboard: New queue on Routing, a card there for each queue with its label to copy and its runners in order (dragged to reorder; what holds each, its settings and taking it out under its gear; Add a runner under them), and a page for each queue whose machine, limits and rules are each opened in place and saved by itself. A queue is renamed on its page (`superci queues update release --name=deploy`): its runners, limits, this month's spend and its jobs stay with it, and a label still naming the old name fails, saying the new one. Nothing changes until a queue is made: your settings are `standard` as they are. See superci.dev/docs/queues. Update your control plane for it.
- Who may use a queue (repositories, branches, tags, events, workflows, forks) is read from GitHub's own record of each job's run, and from GitLab's of each job, never from the label. GitHub hands a waiting job to any runner with its label, so a runner of such a queue asks the control plane about the job it was given before its first step, Windows ones too: a job the queue refuses fails there, saying which rule did not hold. A refused job gets such a runner of its own (ten an hour for a repository at most), so it fails at once rather than waiting a day; a refused GitLab job is cancelled, and one a GitLab runner begins is judged as it begins.
- A repository can be pinned to a queue (`superci queues update eu --pins=acme/eu-app`): its jobs run there and nowhere else, whatever their labels say. A queue with branch or tag rules gets GitLab runners that take jobs of protected refs only. A queue cannot list `pull_request_target`, `workflow_run` or `issue_comment` runs, nor take workflows without branches or tags (a pull request can change a workflow's file); its machine must fit one of its runners. Past ten refused jobs in an hour, a repository's refused job's run is cancelled.
- A machine is not started when what it could cost over its queue's longest job does not fit in what is left of a limit for the day (the CI's, its account's, its queue's): one start never takes a day past its limit. A start refused for it says what makes room.
- Jobs list their queue: `superci jobs list --filter=queue:release`, a job's page says its queue, and a list says each job's queue under its runner when they went to more than one. A wait for a runner's jobs at once says the queues that share it.
- A control plane put back to an older version for a while runs every job as the default queue would: the order it reads is the default queue's, and an order it changes is the default queue's from then on. One older than 0.21.1 forgets the queues as it writes the settings.
- On-demand machines for only the jobs that ask for them ([#54](https://github.com/supercorp-ai/superci/issues/54)) are a queue: `superci queues create release` and `superci runners order aws-on-demand --queue=release`, with `runs-on: superci/queue=release` on those jobs, and the default queue on spot machines alone. Asked for by Philipp ([@Tentoxa](https://github.com/Tentoxa)), whose pull request this grew from.
- AWS and Modal runners run as many jobs at once as their account allows unless a number is set for them (it was 20 for each): a big matrix no longer waits on a limit of SuperCI's own while the account has room. When AWS refuses a machine for its CPUs at once, the job goes to the next runner in the order, as before; budgets still cap what is spent. Cloudflare, whose containers have no limit of their own, still runs 20 unless set. `superci runners list --json` says `jobs_at_once` as `null` for a runner with no number of its own on AWS or Modal (it was 20). Asked for after [@alen-hubora](https://github.com/alen-hubora) found the 20 ([#40](https://github.com/supercorp-ai/superci/issues/40)). Update your control plane for it.
- The dashboard's pages, redone around queues and providers. Runners is now Routing (`?p=routing`: where jobs go, a card for each queue, what all of them may spend in a chip at the top that says when a limit is reached) and Providers (`?p=providers`: where runners come from: a card for each account, opening its page with its runners, what it may spend and AWS's own budget for it, its network or runner image, what AWS allows it, and removing it). Repositories has a card for each GitHub organization and GitLab with one Connect a code host button; Settings opens each number in place; Runs is one page, by run or by job; Workflows says how a label names another queue; the control plane's region is said by its name. On a control plane older than 0.21.1, New queue says to update it first.
- A control plane keeps the settings a newer SuperCI wrote that it does not know, as they are, whenever it writes the settings: during an update, or after one is rolled back, nothing a newer version keeps is lost. It dropped them.
- A Modal job with a GPU is priced at Modal's prices as they are now: T4 $0.54 an hour (was $0.59), L4 $0.74, A10 $0.99, L40S $1.99, A100 $2.19, H100 $4.29, H200 $4.99, B200 $7.49. What a job cost and the dashboard's spend said the old ones.
- The GitLab connection says when its token ends, on its page and in `superci connections list`, and from two weeks before, on the Repositories page too, with a new one asked for; one GitLab refuses (it ended, or was revoked) is said the same way. GitLab gives a new token 30 days unless another date is set: the connect dialog asks for the latest it allows (a year on gitlab.com). A token that ended stopped GitLab's jobs with nothing said.
- A job GitHub tells of as ended before it tells of it as begun (it sends its events in no set order, which a job of a second or two can show) has its time on its page and in the lists, from when GitHub says it began. It had none.
- Two jobs that ran on each other's machines are listed as themselves when one machine ended with the other job's work before its own job began elsewhere (the dashboard listed both rows as the job that ended first).

Thanks to Philipp ([@Tentoxa](https://github.com/Tentoxa)), who asked for on-demand machines kept for the jobs that need them and wrote the first version of it ([#54](https://github.com/supercorp-ai/superci/issues/54)), and to [@alen-hubora](https://github.com/alen-hubora), whose jobs waited past 20 at once ([#40](https://github.com/supercorp-ai/superci/issues/40)).

## 0.21.0 — 2026-12-01

Lists find any job or run of the last ninety days

- Lists find any job or run the control plane keeps (ninety days), not only the latest fifty: `superci jobs list` and `superci runs list` take `--filter` in GitHub's search words, `--limit` (20 unless set, at most 100) and `--after=ID` for the next page, which the list's last line gives. `--filter='repo:acme/app status:failed created:>=-7d'`, `--filter='workflow:"Build and Tests" branch:main created:2026-11-29'`, `--filter='runner:aws spot:true cost:>0.50 duration:>10m'`: a key is a field of the list's JSON, commas for either, a `-` before a key for not, `>`, `<` and `a..b` for times, numbers, durations and dollars, a time as a day, a moment or how long ago (`-7d`). `superci jobs list --help` lists the keys. The dashboard's Runs and Jobs pages take the same filter in a box above them, kept in the page's address, with "Show more" for the next page. Paged by the control plane: update it for these; an older one gives its latest, said as that. A control plane put back to an older version for a while and then updated again lists the runs of that while too. Asked for by Philipp ([@Tentoxa](https://github.com/Tentoxa)), who added a day's jobs.
- `superci jobs retrieve ID` and `superci runs retrieve ID` read any job or run the control plane keeps. A job no longer among the latest fifty was not found. By Philipp ([@Tentoxa](https://github.com/Tentoxa)).
- What a machine uploads to the image store is no longer in its job's cost or counted toward your limits. It was charged as data sent to the internet ($0.09 a GB), which AWS does not charge within a region: about $0.10 more on a job that built 1.2 GB of image. Found and fixed by Philipp ([@Tentoxa](https://github.com/Tentoxa)).
- The image store keeps only layers pulled from a registry. Layers a job built itself were uploaded after every run and never read again. By Philipp ([@Tentoxa](https://github.com/Tentoxa)).
- Image builds in a run from a computer read their layers from the `type=gha` cache. Its token lacked `nbf`, which BuildKit asks for, so every build there ran without its cache. By Philipp ([@Tentoxa](https://github.com/Tentoxa)).
- A pull request started with `superci runs create --event=pull_request` names its repositories as GitHub does, so jobs kept from forks' pull requests (`github.event.pull_request.head.repo.full_name == github.repository`) run. They were skipped. By Philipp ([@Tentoxa](https://github.com/Tentoxa)).
- The JSON of `superci jobs list` and `superci runs list` has plain field names, the keys a filter takes: `status` (passed, failed, cancelled, skipped, done, running, waiting, starting), `repo`, `workflow`, `job`, `branch`, `host`, `runner`, `machine`, `cpu`, `region`, `spot`, `created_at`, `duration_ms` and `cost_usd`. `state`, `ended`, `in`, `took` and `usd` are gone, and so is `jobs list --run=ID`: `--filter=run:ID`.
- A region the runner image is not published in (Stockholm, Spain, …) is added like any other: your account's copy of the image is made as the region is set up, about seven minutes, and about $1.50 a month for its storage. It is the kind jobs boot now: copies were only ever of Ubuntu 24.04, which `runs-on` no longer boots by default, so such a region had no image for most jobs. An update of the control plane copies in the build it uses of each kind you keep copies of. A job asking for a kind a region lacks (arm64, GPU, Windows) runs elsewhere, or waits when it names the region, saying the command that copies it in, and the dashboard offers it with one press: `superci images create REGION --kind=KIND`. Copies are made and removed only with your own sign-in, never by the control plane. Copies by kind by Philipp ([@Tentoxa](https://github.com/Tentoxa)).
- The AWS regions offered are the ones your account has: any region AWS lists for it can be chosen (Spain, Zurich, Paris, …), and opt-in regions it has not turned on are shown as such, with where to turn them on. Only twelve regions could be chosen before. By Philipp ([@Tentoxa](https://github.com/Tentoxa)).
- An AWS control plane decrypts its secrets only when one of them changed. It read them all every 15 seconds at most, every second with a dashboard open: some 300,000 requests to KMS a month with nothing running, about $0.85. Found, measured and fixed by Philipp ([@Tentoxa](https://github.com/Tentoxa)). Update your control plane for it.
- A job whose spot machine AWS took back, run again together with another job of its run, is said as run again. Once the new attempt passed, it was said as "not run again: its run passed without it".
- `superci planes update` from a SuperCI older than the control plane is refused, saying to update SuperCI first, and so is the dashboard's Update. A teammate on an older SuperCI put the older version back on the control plane, with only a line saying from which version to which.
- The dashboard's Usage shows its four figures and their charts for a period with no jobs, empty, instead of a line saying there were none.
- Spot machines AWS takes back keep jobs off the type and zone that took them back, then off that region, and off spot machines only when no region is left, each AWS account by its own. Two taken back within 15 minutes sent every job to on-demand machines for half an hour before. A job run again on a spot machine, the order having nothing else for it, says so in its log and on its page, and the Runners page says what spot jobs are kept off for now. Found by [@alen-hubora](https://github.com/alen-hubora), fixed by Philipp ([@Tentoxa](https://github.com/Tentoxa)).

Thanks to Philipp ([@Tentoxa](https://github.com/Tentoxa)), who found the regions, the requests to KMS, the copies by kind, the spot reclaims, jobs past the latest, uploads counted as sent, built layers kept, the cache in runs from a computer and their pull requests, and fixed each, and to [@alen-hubora](https://github.com/alen-hubora), who found jobs run again after a spot reclaim going back to spot.

## 0.20.5 — 2026-11-28

Jobs can be held to one AWS region, and Cloudflare keys are taken at once

- `superci keys create` on a Cloudflare control plane ends with the key taken, and `keys delete` with it gone. The Worker now hands its control plane the read keys as they are at each request: the control plane read them from what it started with, so a key written was not taken until it started again, and the command said it had not been taken. Found and fixed by Nathan Palmer ([@nathanpalmer](https://github.com/nathanpalmer)).
- `runs-on: superci/region=us-east-1`: a job's machine starts in that AWS region alone, for a job that must start where its network is (a NAT gateway or a peered network in one region). AWS's runners that start machines there take it, and no other provider; a region none of them is set up in fails the job, saying so. The same key as `superci machine update --region=REGION`, and Region in the dashboard's default machine and its machine picker, among the regions the control plane is set up in. Update your control plane for it: one from before refuses a job whose label has a region, and setting one on the default machine is refused until then (it would have been dropped, and jobs started in any region). Asked for by [@Hogyny](https://github.com/hogyny).
- A provider with no number of jobs at once set says the 20 it runs, on its row and in its settings on the Runners page (the field said "No limit") and in `superci runners list`. Jobs past 20 waited, with nothing to say why until one read the code. Found by [@alen-hubora](https://github.com/alen-hubora).
- An AWS control plane's function may run for 180 seconds, and an update keeps a longer time set on it in AWS. A sweep of a CI with hundreds of jobs waiting ran past 60 seconds, was cut off, and jobs waited up to half an hour; each update put back 60. A sweep now reads the live jobs and the month's spend once, not again for each job waiting: with 40 waiting it read some 80 records more for each, and with hundreds the sweep ran past its time, which is where the waits came from. A sweep found going is taken as cut off only once a call could have run that long, so two never start a machine for the same job. Found by [@alen-hubora](https://github.com/alen-hubora). Update your control plane for it.
- Jobs boot RunsOn's image builds of 25 and 26 November 2026 (Ubuntu 24.04 and 26.04, x64 and arm64, Windows, and Ubuntu 24.04 with GPUs), tried on each kind before this release. RunsOn had deleted the builds 0.20.1 to 0.20.4 were tested with, so jobs booted its oldest one left and the dashboard asked for an update that changed nothing. Update your control plane for it.
- The dashboard's Overview says when its control plane does not take this computer's key (it expired or was replaced), and what to do, half a minute on, as the other pages do; at once, with a Sign in button, when the key ended along with the cloud's sign-in, so none can be handed until you sign in. It went on showing "Reading your control plane…" for ever.
- The sign-in a refused key asks for names the workspace when several are kept on this computer: `superci login --workspace=ID`. `superci login` alone was refused there until told which.
- `superci runners create aws --account=ID` stops, saying so, when the control plane does not answer whether it has AWS runners yet. It was taken as having none, and the account named as its first.
- A dashboard left running keeps your sign-ins when another program is midway through writing them. It read the half-written file as every sign-in ended, and removed it.
- Deleting a control plane takes its Cloudflare launcher out just after you signed in to Cloudflare again in a terminal. It was left in Cloudflare, and nothing said so. When Cloudflare does not list your accounts, the launcher is named among what was left.
- A move bringing AWS runners to a Cloudflare control plane checks their account's sign-in before anything moves: one AWS ended stops it at once, said by its account. It stopped partway through.
- A setting changed by hand in the control plane's cloud (AWS's `ROUTING` parameter, say, for one provider's jobs at once) is taken alone: the limits, order and launchers set in the dashboard or with `superci` since stand. The control plane took that copy whole, putting back whatever it held from before. Found by [@alen-hubora](https://github.com/alen-hubora). Update your control plane for it.
- `superci runs create` refuses a workflow with a step its runner cannot be handed (a `wait` step with an `if`, say), saying the job and line, before anything is sent; the control plane refuses one in a workflow a job calls. Such a job was never started and said nothing: the jobs that need it were never started either, and `runs create` never returned. In a run made before you update the control plane, such a job ends failed, saying why, and the run ends.
- A job ended for running past a longest time of one hour says "1 hour", not "1 hours".
- `superci status` says a Cloudflare sign-in Cloudflare no longer renews as ended, with `superci login cloudflare` to sign in again. It said Cloudflare as signed in until a change that needed it found out (`superci planes update` then left the Cloudflare launcher as it was).
- A matrix's `max-parallel` holds in a run from a computer: no more of its jobs run at once, and the next starts as one ends (`strategy.max-parallel` says it). All its jobs started together.

## 0.20.4 — 2026-11-11

Each control plane is changed with its own account's sign-in

- A preempted Modal Function stops its job in seconds. Modal stops one with SIGINT, which never reached GitHub's runner: the job stayed in progress until GitHub gave up on the lost runner, about twelve minutes, every step red, and the control plane heard of it only when Modal started the same input again. Now the control plane is told at once and the runner interrupted, as on a spot machine AWS takes back: the job's steps hear the interrupt and the job fails within seconds, then runs again once its run has finished. Found, measured on a real workspace and fixed by Taras Kornichuk ([@artile](https://github.com/artile)). Update your control plane for it.
- A job whose machine was lost is not run again when its run passed without it (a job that may fail, `continue-on-error`): a new attempt would only cost a machine. By Taras Kornichuk.
- A control plane in any AWS account or Modal workspace SuperCI is signed in to is changed with that one's sign-in, whichever is in hand: created there (`superci planes create modal --account=WORKSPACE`), moved to and from, updated, deleted, its settings and keys written. A command naming one other than the CI's own (`planes update ID`, `planes delete ID`, a move) used the first sign-in of its cloud, or refused, saying SuperCI was signed in elsewhere. Found and first fixed for Modal by Taras Kornichuk ([@artile](https://github.com/artile)), who tried it on real workspaces.
- Deleting a Modal control plane deletes the Dict of each kind of its records too (`…-k-…`), not only its state and settings.
- `superci planes update ID` with an id not known here says so. It updated the control plane in use in its place.
- The expired keys of an AWS control plane in a further account are tidied in that account. They were looked for in the account in hand, and stayed.
- Control planes are looked for in every Modal workspace signed in to, as in every AWS account: one in a further workspace was not found by a later command, or on another computer.
- A sign-in its cloud ended in one AWS account or Modal workspace, beside others still signed in to, is said by that account or workspace (`superci planes list`, the dashboard, and each change that needs it) until it is signed in to again: `superci login aws --add`, `superci login modal --add`. It was forgotten without a word, its control planes and runners no longer shown. The others go on: a control plane in a further account or workspace is updated and deleted with its own sign-in when the first one's has ended, which said to sign in with AWS first.
- Updating or deleting a control plane in another account from the dashboard leaves the account in hand as it was. The pages and later changes went on with the other account's sign-in.
- A move between control planes is not stopped by an AWS sign-in that ended when neither of them is in AWS.
- A command that changes a setting acts on the control plane named with `--plane=ID` (or `SUPERCI_PLANE`) when it is not the one in use: `superci keys create NAME --plane=ID`, its limits, its order. It was refused as not among the control planes here.
- A move brings each kind of runner in its own account: AWS runners with the sign-in to the account they are in (it asked to sign in with AWS when another account was in hand), a Modal launcher in its own workspace (with that workspace not signed in to, it was deployed in the one in hand, where its jobs then ran and were billed), and a Cloudflare launcher in the account it is in (it went to the first account the Cloudflare sign-in reaches). One whose account is not signed in to is asked for before anything moves.
- The control plane's permissions read the AWS role in every account signed in to, with that account's sign-in: a role in an account not in hand was shown as one to sign in for, and never read.
- The control plane's page offers Update for a control plane whose account or workspace is signed in to beside one that ended.
- With several AWS accounts or Modal workspaces signed in to, a new control plane or runners outside the control plane's own cloud are made only in the one named: `superci planes create aws --account=ID`, `superci planes create modal --account=WORKSPACE`, `superci runners create aws --account=ID --region=R` (the CI's own AWS runners, while it has none), `superci runners create modal --account=WORKSPACE`. Without one, the command and the dashboard ask which, and nothing is made. They went into the one in hand. The dashboard's own buttons name the one their row says.
- A command naming a control plane with `--plane=ID` acts on it for that command alone. It became the one in use from then on where no control plane serves a code host, and deleting it was then refused as the one in use.

## 0.20.3 — 2026-11-09

The control plane's page sums spot CPUs across regions

- The control plane's page says how many spot CPUs its account may run at once across every region its spot machines start in (300 in N. Virginia and 300 in Ohio: 600, 150 jobs of the default size), and each region's own. Opened before the Runners page, it knew only its home region's and said that alone.

## 0.20.2 — 2026-11-07

A Modal control plane keeps its records through an idle week

- A Modal control plane nobody uses for a week keeps everything it holds. Modal drops a Dict entry after seven days with no read or write of it, and such a control plane reads nothing: its sign-ins and device keys, its settings (the order, accounts and runners), its signing key, a moved control plane's standby mark, and the days' totals and the month's spend that limits count were all lost after an idle week. Once a day it now reads every entry of each of its Dicts, never writing one back. Found by Taras Kornichuk ([@artile](https://github.com/artile)), who also made the settings it reads at each request be read entry by entry. Update your control plane for it.

## 0.20.1 — 2026-11-03

Jobs boot the image build this version was tested with

- A container's processes may signal each other again on AWS's Ubuntu 26.04 machines. RunsOn's image of 2 November 2026 boots a kernel (7.0.0-1016-aws) under which Docker's default AppArmor profile denied every signal inside a container (moby/moby#54099): Postgres never started, and builds that stop their workers failed with EACCES. Each Linux machine now sets `kernel.apparmor_restrict_unprivileged_unconfined=0` before Docker and the runner start, kept in `/etc/sysctl.d` so a package installed by a job does not undo it. A machine runs one job and is thrown away, so this hardening of a shared host buys nothing there. Update your control plane for it.
- Jobs boot the build of RunsOn's image that this version of SuperCI was tested with, not each new one as it comes out: a new build reached every job at once before, as the one above did. Each kind of image (Ubuntu 24.04 and 26.04 on x64 and arm64, with GPUs, Windows Server 2025) is pinned to a build, and a release moves the pins. RunsOn keeps only its last three builds of each: once it has deleted the pinned one, jobs boot the oldest newer one left, and `superci status` and the dashboard say so and ask for an update. Your own copies of the image, in regions RunsOn does not publish in, are made of the pinned build too. Update your control plane for it.

## 0.20.0 — 2026-11-02

Several AWS accounts and Modal workspaces run one CI's jobs

- Several AWS accounts run one CI's jobs too: `superci login aws --add`, then `superci runners create aws --account=ID --region=R [--name=WORD]`. Each has its own role, machines, regions, spot notes and limits; a CI keeps one cache, in its first account, which machines elsewhere reach by links. Limits for any account: `superci accounts update WORD`. Each account's bill is kept in the control plane, so every computer of a CI shows it.
- A Modal launcher that has not been used for a while is woken before a job's machine is asked of it. Starting from nothing took longer than a control plane waits, and the job then showed no machine with a note left over from waiting.
- Several Modal workspaces run one CI's jobs, each its own runner with its own limits and spend: `superci login modal --add` signs in to one more, and `superci runners create modal --account=WORKSPACE [--name=WORD]` adds it. A runner's word stays for good. Deleting one keeps what it spent counting toward its account's limit, and its word comes back only for the same workspace. Updating, moving and deleting a control plane handle each launcher with its own workspace's sign-in and say which they could not reach. Sign-ins by Taras Kornichuk ([@artile](https://github.com/artile)).
- Repository rules and the one default provider are gone: a workflow's label picks a provider (`runs-on: superci/provider=modal`) and the order does the rest. Neither could be set for a long time. Updating a control plane that still has one says which, with the label that does the same.
- Changes made at the same moment on several computers are all kept. The order, limits and launchers are kept by the control plane and written through it, each change to the one field it changes: a dialog's change no longer writes back the fields it showed but did not change, over a teammate's change to them. A field changed on another computer since the page showed it is refused, saying what it is now, with Set it anyway for that field alone; a command is taken as said. They were written into the cloud's own settings whole, the last write winning. An older SuperCI's change is still taken, as before. Update your control plane for it.
- A Modal control plane makes every write from one container. Its sweep ran in a container of its own beside the one that answers requests, and an update ran the old one beside the new for a while: as Modal's store cannot write over only what was read, two could take the same job, or lose a change. Now the minute's schedule has the sweep run where the requests are answered, and an update stops the old container as the new one starts (requests meanwhile wait a few seconds). Jobs run in an app of their own (`superci-jobs-<id>`), so an update never stops them. Update your control plane for it.
- A Modal control plane answers GitHub's and GitLab's events first and starts the job's sandbox after, as an AWS one does: each of its reads and writes is a call to Modal's API, and the event's answer took most of the ten seconds GitHub waits before it counts a delivery as failed. Each write with its end is one call now, its Dict's calls made side by side. Update your control plane for it.
- A control plane's status reads the newest jobs from one record, where a Modal or Cloudflare one listed every job of the last 90 days at each look; and what jobs are still going and the days' totals once, not three times and twice. Update your control plane for it.
- A Modal deploy works in any Modal workspace, however new: SuperCI tells Modal's client which image builder version to build with (2026.10, with Modal's client 1.6.3), where it took the workspace's own, and a client refuses one newer than it knows. A workspace made now is on 2026.10, which SuperCI's client before refused. By Taras Kornichuk ([@artile](https://github.com/artile)), who moved the client to 1.6.3. Update your control plane for it.
- A Modal control plane or launcher deploys in a Modal workspace that has nothing of SuperCI's yet. Modal had begun to refuse to create an app for a client whose version it could not read ("Could not determine the SDK version for client type CLIENT_TYPE_LIBMODAL_GO"), and SuperCI said its own: it now says Modal's Go SDK's, as that SDK does. By Taras Kornichuk ([@artile](https://github.com/artile)).
- A Modal sign-in ends once it is approved in Modal's tab, whatever the dashboard's tab does meanwhile. Modal hands the token only to a call waiting at that moment: one now waits all the time. By Taras Kornichuk ([@artile](https://github.com/artile)).
- What Modal says of a client release it will stop taking is said: by `superci` when it asks Modal, above the dashboard's pages, and in `superci status` from the control plane, which keeps what its launchers and its own client heard. Update your control plane for it.
- Updating the control plane updates its Modal launcher too (as it did a Cloudflare one), with a Modal sign-in to the workspace it is in: it kept the Modal client it was deployed with.
- Modal Functions are a row of their own in the order, taken out until put in: `superci runners order modal-functions modal` (a further runner's is `WORD-functions`). They are deployed when the row goes on. A Function costs a third of a sandbox ($0.0000131 a core-second and $0.00000222 a GiB-second, against $0.00003942 and $0.00000667), and jobs are priced so. Modal may preempt a Function and start it again: it then starts no runner (GitHub's registration is used up) and says so, and the job is run again by itself further down the order once its run has finished, once at most. `superci status` and the dashboard count this month's preemptions and the jobs run again. Its Functions, one per image, are deployed in that workspace when the row goes on, when an image is added or changed, and with `superci runners create modal`. Taking the row out goes back to sandboxes. Update your control plane, and a Modal launcher, for it. Asked for by Taras Kornichuk ([@artile](https://github.com/artile)).
- A job on Modal can start from an image of your own, with a repository's tools in it already: `superci runner_images create rust-ci --reference=ghcr.io/acme/ci:2026-10`, then `runs-on: superci/image=rust-ci`. A label is split at each `/`, so it names the image and the control plane keeps its address. Make the image FROM `ghcr.io/actions/actions-runner`; a job whose image has no GitHub runner, or one Modal cannot pull, fails at once, saying so. A private registry needs a Modal Secret (`--modal-secret=NAME`). A new build goes in under the same name in one change, so no job finds the name missing meanwhile: `superci runner_images update rust-ci --reference=ghcr.io/acme/ci:2026-11`. AWS and Cloudflare refuse such a job, saying why. Update your control plane, and a Modal launcher, for it.
- A run from a computer whose workflow names `actions/checkout` by its commit (`actions/checkout@3d3c42e…`, as security guides advise) checks out the working tree as with a version (`@v4`). GitHub's runner took its own copy of GitHub's checkout, kept on the machine by that commit, which failed asking for a token. Update your control plane for it.
- A run from a computer whose checkout names a full path inside the workspace (`path: ${{ github.workspace }}/src/github.com/acme/app`, as Go projects do) checks out there, as GitHub's checkout does; one outside the workspace is refused, saying so. The full path was put under the workspace again, so the steps after found no checkout. Update your control plane for it.

## 0.19.21 — 2026-10-27

Spot machines are asked for across regions, cheapest first

- A spot machine is asked for first among the pools near the cheapest in any of its regions, then in each region whole. When the first region had no room for the cheapest type, its dearer types were asked before the next region's cheap one: a job whose label names `family=c8a+m8a+r8a` got r8a in N. Virginia at three times the price, and Ohio's c8a was never asked. The first region still counts 15% cheaper. Update your control plane for it.

## 0.19.20 — 2026-10-26

Jobs, caches and layers hold through a control plane failing midway

- The spinner beside a step that takes more than one line ("Uploading the new functions (the control plane and its Docker image converter)", in an update) stays round, beside the step's first line. The step's text squeezed it into an oval.
- A job whose runner said it had ended, in a request the control plane could not finish (its store or a call failing midway), is ended when the runner says so again, and its machine stopped. It stayed running, its machine paid for until its time was up, because the runner's second word said nothing new. The same for a runner saying it took its job. Update your control plane for it.
- A GitHub job's end that the control plane could not keep is kept when GitHub sends the event again. Its runner was forgotten before the end was kept, so the event sent again found no job. Update your control plane for it.
- A job of a run from a computer whose start failed midway is started again by the control plane's upkeep. It stayed "started" with nothing started, and the run never ended. Update your control plane for it.
- A run from a computer refused when it is created leaves nothing behind. Its record was kept, and the upkeep started the run anyway after `superci runs create` had said it failed. Update your control plane for it.
- A job's cache or artifact is not lost to a passing failure: the control plane failing to read the job's token for a moment (its store, or GitHub's keys) is answered as a failure the machine asks again, not as a refusal it takes as final. Update your control plane for it.
- A Docker layer a machine uploaded is kept when the control plane fails partway through taking it (its store, or S3 checking the upload): its record stays until the layer is being converted, and a conversion is noted before it is asked for. Such a layer was lost, or left "being converted" until it timed out, and the next job pulled it again. Update your control plane for it.
- A command that names a control plane (`--plane=ID`) acts on it after another was in use in the same workspace. It was refused as "not among the control planes here" once a command had read the other one.
- Removing AWS runners from a control plane that no longer knows any AWS account says it is done. It asked to sign in to an account with no number.
- A job the control plane took as its store failed to index it is let go, to be taken again. It was left for nothing to look after. Update your control plane for it.
- A control plane from before 0.19.0 building its jobs' indexes a part at a time indexes the job each part ends at, and counts its run. That job was passed over. Update your control plane for it.
- An AWS control plane reading many records at once while DynamoDB is busy reads every one of them. Records DynamoDB still left for later after eight tries were taken as not there: a job or a cache entry could look missing for that moment. Update your control plane for it.
- A Cloudflare control plane reads its settings as the others do: the secrets kept for runs from a computer are listed and given to its runs, Settings lists each device's key, and AWS runners turned off stay off. It read none of them. Update your control plane for it.
- A Cloudflare runner whose container Cloudflare fails to stop says why, for the control plane to try again. It failed with an error Cloudflare's runtime reported as uncaught. Update your control plane and its Cloudflare launcher for it.
- A job on Modal ends as soon as its steps do, and a Modal control plane answers several requests side by side: a job whose steps take a second takes 5 seconds, where it took over 4 minutes, its machine paid for meanwhile. It answered one request at a time, and its runner's asking for messages, the CLI following a run and the job's own calls (its end too) each waited for the others. Update your control plane for it.
- A Cloudflare launcher asked to start a runner in a place Cloudflare has no location for refuses it, saying so, and a Cloudflare control plane whose containers' location is not one of Cloudflare's starts them in eastern North America, as by default. Such a location went to Cloudflare as it was. Update your control plane and its Cloudflare launcher for it.
- Setting up Cloudflare runners sends a chunk of the runner image that Cloudflare's registry fails (a 500 of its own) again, twice. One such failure ended the setup.
- A job whose spot machine AWS took back is not run again when its branch has a newer push whose run of the same workflow is still going. Run again, it came after that run, and a workflow that cancels runs in progress (`concurrency` with `cancel-in-progress`) cancelled the newer push's run before any of its jobs began. Its page says why. Update your control plane for it.
- Whether the GitHub App is installed is not kept while there is no App yet. A dashboard that asked before the App was made saw it not installed for a minute after it was. Update your control plane for it.

## 0.19.19 — 2026-10-21

Machines GitHub holds jobs back from are ended, and long logs read whole

- A control plane asked for a job's log by an id that is no job's, or of a GitLab by a name that is none, answers 400 with what was wrong (it answered 500, as if it had failed itself). Update your control plane for it.
- `superci jobs retrieve ID --out=FILE` of a GitLab job whose log is over 4 MB says the control plane gives only its last 4 MB, and that GitLab's page of the job has it whole. It said a newer control plane would give it whole, which none does for GitLab.
- Remove from SuperCI only, when removing a runner provider in the dashboard, removes it from SuperCI only. The button's choice was lost as the dialog was sent, so it removed the provider in its cloud too, or asked to sign in there.
- Settings keeps what is this computer's own while the workspace's control plane does not take this computer's key: its id, signing out, and removing the workspace when there are others. The page showed only why the key was not taken, so a workspace kept twice could not be removed there.
- A machine that came up and waits while GitHub keeps its job queued (as when GitHub's Actions hand out jobs late) is ended, and the job waits ten minutes with no machine before another is started, saying GitHub has not handed it out. Such a machine was ended and another started in its place, twice, each paid while it waited, and then the job failed saying the cloud did not start a machine for it. Update your control plane for it.
- A long job of a run from a computer shows its log while it runs. Its page could say "the control plane answered 502 Bad Gateway" once the job had logged a few MB: an AWS control plane gave each step's log whole beside the log asked for, and measured its answer before the encoding AWS's function URLs add, so it went over the 6 MB an answer from AWS may be. Update your control plane for it.
- A job whose machine did not start three times fails on GitHub too, saying why, when GitHub still has it queued. It failed in SuperCI only, and GitHub kept it queued, with no machine coming, for up to a day. Update your control plane for it.
- The dashboard's Set up a control plane page goes on to Overview by itself once the deploy has made the control plane (to its own pages, with others beside it). It showed the list of control planes instead, and went on nowhere.
- A computer's new key, handed to a control plane, is said once to be on that computer. The control plane's answer was taken for a failure, so it was said twice more, a second apart, and every new key held up a page or a command for three seconds. Update your control plane for it.
- A secret taken out that the control plane still has half a minute later is said as that, as a new value not taken is. `superci secrets delete` and Settings said it was taken out, and runs went on getting it.
- A control plane standing by for a move that was not finished, found in the account by a dashboard that did not know of it, is listed with the CI's control planes, where the move can be finished. It was listed as another CI, which nothing here could move to or delete.
- The dashboard takes a port only when it is free on both of this computer's loopback addresses. Taken on one (another program on 127.0.0.1, as `wrangler login` has 8976), it started on the other alone, where a browser opening localhost could reach that program instead, Cloudflare's sign-in among them; and `superci dashboard` with SUPERCI_PORT named it in use only where IPv6 is off.
- A job written by another request just as a control plane made the indexes of the jobs it kept from before them is listed among the newest jobs. It was left out of them, and of the dashboard's list of jobs, until its record went. Update your control plane for it.
- A job of a run from a computer still waiting for room when the run's records go, a day after it started, fails saying the run is gone. A machine was started for it once there was room, and its runner found no job to take. Update your control plane for it.
- The dashboard's AWS account section, beside a control plane whose machines start in several regions, puts each region on a line of its own: how jobs use it ("Spot, favoured · on-demand", "Spot when cheaper", "Not used"), how many spot CPUs AWS lets it run there, and Copy into it where the runner image is missing. CPUs at once adds up the spot regions in use, and Ask AWS for more offers each. It said the regions allowed in one line and CPUs for the first region only.
- A job's page says its AWS machine in three rows: Machine ("c8a.xlarge · 4 CPU"), Spot or on-demand (and why on-demand), and Region with its zone. The region was not shown, and a spot machine was not said to be one.
- A job's start says "spot" of the machine AWS gave, as it says "on-demand": "spot r8a.16xlarge in us-east-1a, AWS's choice of 14 pools". Without the word it read as an on-demand machine.
- A region AWS answered with an error rather than yes or no (as while an organization's policy is changed) is not offered on Runners as if allowed: it says AWS did not say, with Refresh. It was offered, and adding it failed.
- A job's spot machine comes from the region where it costs least: with several regions on Runners, each one's spot prices are read and the first region counts 15% cheaper (its cache and Docker layers are there). A region later in the list was asked only once the first had no spot machine at all, however much cheaper it was: a 4-CPU machine in Ohio costs a third less than in N. Virginia today. On-demand machines still go in the regions' order. Update your control plane for it.
- When the cheapest pool has no spot machine, the pools asked together next are only those within a quarter of what the job would cost on it (spot price for the speed); the others come after, in a request of their own. AWS weighs a pool's spare machines before its price, so asked for all of them at once it took r8a.16xlarge at $2.83 an hour beside m7a at $0.73. Update your control plane for it.
- No spot pool priced over the on-demand price of the cheapest machine that fits is asked for. Such pools are named on the job's page. Update your control plane for it.
- A machine with more memory than asked for (r8a, r7a, r8g) is asked for only where no general machine has the memory with as many CPUs. For 64 CPUs that leaves m7a, m8a and the others, not r8a at twice their price. Update your control plane for it.
- AWS jobs can get Intel's machines too (c8i, c7i, m8i, m7i), for more spot pools to choose from: in Ohio today, c8i.xlarge is the cheapest 4-CPU spot machine. Each of their CPUs counts a quarter slower than AMD's (it is half a core), so they are chosen when their price makes up for it. Update your control plane for it.
- A job's page says why its spot machine is the one it got: its price, the cheaper first choice that had no machine, and what was not asked for its price. Update your control plane for it.

## 0.19.18 — 2026-10-19

Artifacts download as GitHub's do, and runs show their summaries at once

- A change's note in the dashboard ("Removed Cloudflare. Left: …") is shown once its page has loaded. A page still loading took it, and it was not shown.
- A job with nowhere to run names the operating systems as they are written: "Nowhere to run Windows: Cloudflare runs Linux only" (it said "windows" and "linux").
- `superci runs create --repo=OWNER/NAME` names the GitHub repository a run is of, for a checkout whose origin is not GitHub's (a copy of it, say). Such a run's cache was its own, apart from what GitHub's jobs saved, and nothing said so: now the run says when its cache is its own, and why.
- A job cancelled while its machine came up shows as Cancelled, saying its machine is ended unless it takes another job. It showed as Failed ("Its machine was lost") and counted among the failures.
- An artifact a job fetches with `actions/download-artifact` is unpacked. SuperCI's machines said it was a plain file, not the zip it is, so newer versions of download-artifact kept the zip as it was, under the artifact's name. Update your control plane for it.
- Following a run (`superci runs create`, `superci runs wait`), a passed job's end and the run's summary come together. The summary waited up to a minute more for steps' logs and results the job's end had already been said without.
- `superci runs retrieve --tests` reads every job's tests that ran, whatever ran it. A passed job with no machine on its record was skipped, so only the failed jobs' tests were shown.

## 0.19.17 — 2026-10-18

A cloud that does not answer is a note, not a broken page

- `superci planes create cloudflare` after the Cloudflare sign-in ended says it ended (it said to sign in), and a Modal token given in SUPERCI_MODAL_TOKEN_ID that Modal refuses is said as Modal refused it (it was dropped, and the command said to sign in).
- A cloud that does not answer at all (Modal or Cloudflare down, say) is a note on each dashboard page, which shows what the other clouds have and keeps working: every page said "Could not reach your cloud", even with the control plane in AWS. `superci planes list` notes it too, and a command that needs that cloud says it did not answer (it said to sign in).
- A job no provider could start says AWS's refusal for want of GPU quota once: "AWS lets this account run no GPU machines yet…" (it said "AWS: AWS lets…").
- A label that names an x64 family (`superci/family=c8id`) or asks for a disk of the machine's own (`superci/scratch=localdisk`) gets such a machine on AWS. Without a size in the label it got the standard machine (c8a, no disk of its own). Update your control plane for it.
- "Sign in again", after AWS refused a sign-in's last step (the account changed on its page midway), signs in again with several workspaces on the computer. It said "Which workspace?", since its link named none.
- A dashboard page whose dashboard stopped keeps what it showed, dimmed, with a bar saying when that was and to run `superci dashboard` again; once a new one runs, the bar says to open the link it printed. The page was emptied to one line. After a short break (the computer asleep), it picks up by itself.
- Overview says "1 job · 1 did not run" (it said "1 jobs").
- Overview's machine time over 6,000 minutes is labelled machine hours (it said "120 h machine minutes").
- `superci keys create --runs` on a control plane too old for run keys says to update it, and one that does not take this computer's key says why (both said it had not answered).
- A sign-in made elsewhere while the dashboard runs (another terminal's `superci login`) shows on the next page; it showed one page later.
- A control plane that does not answer is said on Runners, Repositories, Workflows, Runs and Jobs, as on Overview. They guessed at what it had: no runners yet, GitHub to connect, jobs out of reach for want of a sign-in.
- A Cloudflare token given in SUPERCI_CLOUDFLARE_TOKEN that Cloudflare refuses is said as that token (the dashboard said the Cloudflare sign-in had ended, and offered to sign in).
- A change in the dashboard that needs a sign-in that ended says so, as commands do (it said to sign in, or that something went wrong).
- Adding a label on a control plane too old for more labels says to update it (it said the control plane had not answered yet).
- Updating a control plane that does not take this computer's key says why (it said the control plane had not answered yet).
- A dashboard page whose control plane does not take this computer's key says why after half a minute (a control plane from before 0.19.13 reads the key under its old name; a key that expired; a newer control plane), with what to do. It kept saying "Reading your control plane…".
- `superci runs create` starts a run as GitHub's events would: its job conditions and `github.event` see the payload GitHub sends, made from the working tree (the branch, the commit, a pull request's head and base). `--label=NAME` gives the pull request labels (its action `labeled`), `--event=workflow_dispatch` with `--input=NAME=VALUE` starts it by hand (other inputs take their defaults, typed as the workflow says, a required one or a wrong value refused), and `--event-payload=FILE` puts JSON over the payload. `github.event` was empty, so a job that read it, a label's say, was always skipped. Update your control plane for it.
- A job's condition reads every item's field after `*`: `contains(github.event.pull_request.labels.*.name, 'x')` read the first label whole, and was false.
- `superci runs create` and `runs wait` keep following a run when this computer loses the control plane for a while (its network or DNS drops, or the control plane is restarting): they say so once, ask again every few seconds, and go on where they were. They ended with an error, though the run went on. After ten minutes with no answer they end, saying how to follow the run again.
- A job's page opens with every step closed, a running job's too, and draws only the log lines on screen.
- A label's `docker-cache` turns the Docker image cache off or on for a job: `runs-on: superci/docker-cache=false` gives it Docker as it comes, nothing kept after it (to time a job cold, say); `true` gives it the cache from its start, even when its last run used no images. `superci machine update --docker-cache=false` does it for every job whose label does not say. Ubuntu 26.04 machines. Update your control plane for it.
- A job's first run gets Docker images from the cache when its repository's other jobs used them: a new workflow, or a job renamed, had Docker as it comes, pulling everything though the cache had most of it from the repository's other jobs. A job whose own last run used none still gets Docker as it comes, and the layers fetched ahead at a machine's start are still those its own job used. Update your control plane for it.
- `superci runs create` and `runs wait` end with each job's Docker images, `--quiet` too: what came from the cache and what was pulled, as `superci jobs retrieve` says them. A machine says this as its job ends, before it uploads what it pulled for the next job (that may take minutes); what was kept, and why not, follows in `jobs retrieve`. Update your control plane for it.
- A machine whose cache for Docker images could not be switched in always gets Docker back. systemd starts Docker three times a minute at most, and a machine's start, the switch and putting Docker back are three already: one more left Docker off for the job.

## 0.19.16 — 2026-10-18

Docker images load faster from the layer cache

- Docker images are kept and served on machines whose files are in memory (`superci/scratch=ramdisk`). The cache was never switched in there: the kernel mounts no EROFS file from memory's filesystem, so its setup turned it off, while each job still said its layers came from the cache (it counted what the cache's index listed). The layers' files now go on a disk in memory, with no disk of their own beside it (and none in the price). A job says layers came from the cache only when they did, and says why the cache was off when it was. On a 16-CPU machine with files in memory, a local Supabase starts in 27 s instead of 32 s, with 6.2 GB of memory used instead of 11.6 (the images are no longer held both compressed and unpacked).
- A machine gets every layer's link with the cache's index at its start, and fetches the layers its job's last run used right away, before Docker asks for them (106 layers, 3 GB, in 3.3 s): its pull then finds them there. It asked for links layer by layer as Docker pulled, and a burst of those waited seconds on the control plane. Layers a job used are kept in the cache as long as jobs use them, as before.

- The cache converts up to 64 of a region's Docker image layers at once (it was 16, the rest a minute apart), so a stack's images (a hundred layers) are there for its next run, not filled over five.
- A job's Docker images say why what was pulled was not kept: no whole file of it on the machine, the cache would not take it, or its upload failed (with the failure's words).
- A job's Docker images count what the cache had already among what was kept: a layer pulled that the cache had (from another run, or another repository's public one) is there for the next job too, and was said as "none uploaded to the cache". Its machine says those apart (`had`).
- `superci limits retrieve` lists every limit spending counts against, each with the command that changes it: the CI's, its AWS account's for a month and a day (its spot and on-demand machines together), and a provider's own. It said "no limit is set" while the AWS account's limit was what refused jobs. `superci accounts retrieve aws` says the account's limits too.
- Whether AWS itself emails is said with them: with no budget in AWS, nothing emails at 80% or 100% (`superci accounts update aws --aws-budget=emails --email=ADDRESS` adds one). With one, `superci accounts retrieve aws` says what AWS has counted against it so far. That is AWS's own bill, hours behind SuperCI's estimate, and its emails follow that count.
- A job refused at an account's or a provider's limit says the command that raises it: "the AWS account reached its $100 a month (`superci accounts update aws --monthly-usd=N` raises it)".
- A label added while the control plane does not answer (it is starting with a new setting) says to try again in a few seconds; it said to update the control plane.
- `superci connections delete github OWNER` for the first organization a control plane was connected with says that its App stays while the control plane does (`superci leave` stops SuperCI); it said "That organization is not one added here".

## 0.19.14 — 2026-10-17

Jobs restarted after a spot reclaim keep their artifacts and say so

- A job of a run from a computer started again after AWS took back its spot machine keeps its artifacts anew, as a new attempt of a job does at GitHub: its first attempt's `upload-artifact` of the same name made the second fail with a name conflict, failing the run though every test had passed. Another job of the run keeping an artifact of that name is still refused, as GitHub refuses it.
- `superci runs create` says a job that was started again, and which job its first attempt was: "Started again on an on-demand machine: AWS took back its spot machine".
- `superci jobs list --run=ID` lists that run's jobs (it took the flag and listed every run's).
- A step whose result its runner never sent is judged by its own lines: tests that failed there mark it failed (✗, not ·), and each is named with its error, as for a step said to have failed. The summary also waits for steps' results as it waits for their logs (a minute at most).
- A GitHub job that waited for spot (your spot limit reached) or was started again after AWS took back its spot machine registers its runner anew: GitHub took its name once, its next try was refused ("A runner with the name … already exists") and the job failed at Set up runner without running. The registration from the try before is taken out first, and a name GitHub still has gets a new one.
- A dashboard page opened while the one before it was still loading stays open: that page's answer, coming after, put it back (a click on Runners or Settings right after the dashboard opened could land on Overview again).
- A job that waited for room under your AWS spot limit says that wait apart in its start: "1m 7s waited for room under your AWS spot limit", then "2.5 s AWS gave a machine" (it said AWS took 70 s).
- `superci runs create` says when the run is over and its summary waits for the steps' logs (its runner sends them after the job, a minute at most): it read as finished, then went on.
- The cache keeps a job's Docker images again: a machine offers what it pulled once its job is over, and by then the control plane had ended the job's record of its runner and answered every layer "no" (always for a run from a computer, often for a GitHub job), so nothing was kept. A job's page and `superci jobs retrieve` say what was uploaded: "97 layers pulled (1.9 GB), none uploaded to the cache" said "kept for the next job".
- A control plane asked with a key it does not take says so (status 401, with its version), where it said "nothing here" (404); a read or run key asking for what needs a device's key gets 403. `superci` says why and what to do, never "No runs yet" or a run not there: the key expired or was replaced (sign in again), SuperCI is older than the control plane (update it), or the control plane is from before 0.19.13 and reads the key under its old name (sign in again, or update it).
- A key an older SuperCI kept (DASHBOARD_KEY_…) is kept under the new name and handed again, instead of being taken for one that expired: two versions used on one computer replaced each other's key at each command, and a dashboard or a command running with the replaced key lost the control plane. A key that is replaced is left to expire, so a command still running with it goes on.
- Commands run side by side on one computer (a coding agent's, several at once) hand the control plane one key between them: each made and handed its own when the computer needed a new one (six commands, six keys, each listed as a device).
- A key handed by a command (not only by a dashboard) says which device it is on: Settings → Keys and `superci keys list` named those "A device".
- `superci secrets create` and `update` ask for the value in a terminal, typed hidden; stdin and `--value-env` work as before.
- `superci planes update --dry-run` says when the control plane is on this version already (it is deployed again, and what this version has beside it is made where missing), and from which version it would update. `superci planes allow --dry-run` reads the control plane's AWS role and says what it lacks, or that nothing would change. An update's step names both functions it uploads.

## 0.19.13 — 2026-10-17

A job says why its spot machine was taken back, and why a machine was second choice

- A job whose spot machine AWS takes back says why on GitHub: an error in its log and among its annotations, beside GitHub's "The runner has received a shutdown signal". Its row says plainly that SuperCI runs it again by itself, off spot machines, once its run has finished (GitHub runs a job again only then): "run again, off spot machines" read as something to do.
- `superci jobs retrieve` gives a running job's log as far as it goes: GitHub has it only as far as its runner has sent it in blocks (minutes behind at times), and what its machine sent after that comes too. It says where the log came from and when its last line was written; `--out` says a running job's is its log so far. `--run=ID --job=NAME` without `--out` found the job and asked for no log.
- A machine other than the first choice says why, with the price: "Not the first choice: AWS had no spot c8a.16xlarge in us-east-1a ($0.135 an hour)", now in `superci runs create` and `superci jobs list` too. When the first choice has no machine, AWS is asked for the cheapest of the others of that size it has room in (it took the one it had most room in: an r8a.16xlarge at nearly three times a c8a's price).
- A job refused spot for your account's spot limit while machines of SuperCI's that just ended still count toward it (AWS counts a machine until it has shut down) waits up to two minutes for spot, asked every 20 seconds, before an on-demand machine. A job whose machine never took it, and so got another, counts what every machine cost.
- `--tests` and `--quiet` name each test that failed as expected, however many ran (Playwright prints no error for them, and passes one that failed for another reason too), and count them over every test: a run of more than 200 tests counted those among the first 200 only. Each run of a test Playwright repeats (`--repeat-each`) is counted, as Playwright counts it: ten runs that failed as expected were said as one. Where several processes run tests at once (`[slot 2] …`), each one's counts are said, and a failed step's last lines are each one's own (they were the last one to end's).
- A runner slow to reach the control plane says what it logged meanwhile at the end of `superci runs create` (a fixed wait of 30 seconds is its retry after a request that failed).
- `superci runs create` waits up to a minute (it waited 15 seconds) for each step's own log once the run is over before it counts the tests: the runner sends a large log after the job has ended, and a step read from the lines sent as it went, some dropped, counted too few (tests that failed as expected came to 6, 9 or 11 where whole logs have 86). When a log still has not come, the counts say they are from what came, and `superci runs retrieve ID --tests` counts it all.
- A run from a computer cancelled before its machine took its job keeps nothing of its secrets (they stayed in the control plane's store for a day). A run key cancels runs from a computer only: it could cancel a GitHub run by its id.
- `superci runs wait` follows a run with a lot of output, also one already over: a run's status gives a job's lines 1.5 MB at a time (asked for whole, one answer was over what Lambda answers with, and the control plane answered 502).
- A job's steps show as GitHub shows them: a parallel group's steps under its row, folded with it, and each step marked background, parallel (with how many steps), wait, wait all or cancel, with the steps it names. For a job of GitHub's, its machine says it once the job begins (from the start of the runner's own log).
- A workspace looks after one CI. Control planes found in its signed-in clouds that are not its own (another CI in the same AWS account, a teammate's) are listed apart, with their names and whose jobs they run, and never taken in by themselves: a new workspace picks one (Use this one, or `superci workspaces update ID --plane=PLANE`) or sets up a new one, and one another workspace here looks after opens that workspace. `superci planes list` lists them apart. A control plane writes whose jobs it runs where its account's sign-in reads it (`OWNERS`), for that list.
- Each CI in an AWS account has a name of its own: renaming one, or setting one up under the workspace's name, is refused when another CI there is called that (whatever the case). Two workspaces on this computer that look after the same CI say so in the switcher and in `superci workspaces list` ("same CI as …").
- Settings → Keys lists who reaches the CI: each computer's dashboard (the computer's name, when its key was made and last used) and the read and run keys made for coding agents and scripts, each with Remove. `superci keys list` lists the computers too, and `superci keys delete DASHBOARD_KEY_…` takes one out (this computer's own: `superci logout`).
- Control planes in one AWS account share one network in each region (made by the first, deleted with the last, and only with no machine in it): AWS gives an account five networks in a region unless asked for more, and each control plane made its own. One made before keeps its own.
- Secrets for runs from a computer, as a repository's are kept for its runs on GitHub: `superci secrets create NAME` (the value from stdin or `--value-env=VAR`, never from the command), `list`, `update` and `delete`, and Settings → Secrets. Each is written with your sign-in into the control plane's own cloud and never read back out: lists say names, where each may be used, when it was set and last given to a run, and who started it. `--repo`, `--branch`, `--workflow` and `--environment` narrow where one may be used, GitHub's patterns too (`release/*`); a job gets the narrowest under each name, and a value given with the run (`--secret`) wins. A run gets only the secrets its workflows name; one named and not kept is empty, as on GitHub, and `superci runs create` says which before the jobs start. Run keys start runs that get them. Jobs GitHub sends get GitHub's own secrets, as before. Moving to another control plane carries them along. Needs `superci planes update`.
- The cache keeps the Docker images jobs pull, for their next runs, on Ubuntu 26.04 machines (`superci/image=ubuntu26`): the next job reads them from your bucket in its region instead of the internet (a local Supabase started in 37 s instead of 100 s, a 2 GB Playwright image pulled in 6 s instead of 22 s). Nothing is asked of you and nothing changes in workflows. After a job, its machine keeps the layers it pulled that the cache lacks, before it goes off, so the job's own time is never touched; a repository's first run is Docker as it comes. A layer any registry gives to anyone may be read by every repository; any other only by the repositories that pulled it. A job's page and `superci jobs retrieve` say what it had from the cache and what it pulled. A job whose last run used images gets a fast disk of its own for them, in its price (about $0.02 an hour); one that used none gets nothing. The Cache page and `superci caches retrieve` say what is kept; `superci caches update --images=false` turns it off. A layer goes after the cache's days unused. A control plane on AWS has a second function for it, `superci-plane-ID-convert`, with a role that may only read and write the `layers/` part of its buckets; `superci planes update` adds it.
- The same words everywhere: a device key (each device's dashboard and commands, named after the device), a read key and a run key (`superci keys create NAME [--runs]`, for coding agents and scripts); a launcher for what SuperCI deploys in Cloudflare or Modal to start machines there for a control plane elsewhere (it was a runner agent; its Worker stays `superci-runners-ID`). The control plane keeps them under the same names (DEVICE_KEY_…, LAUNCHERS): `superci planes update` moves what it kept under the old ones (DASHBOARD_KEY_…, AGENTS) and takes those out. A device still on an older SuperCI reaches an updated control plane once it is updated too. Settings → Keys lists them in rows that fit the card.

## 0.19.12 — 2026-10-17

A run from a computer prints each line once

- A run from a computer no longer prints a line twice, or says a line will follow when nothing was missing: GitHub's runner leaves empty lines out of what it sends as a job goes, but counts them. Lines really missing are printed once the step's log is in, as "which came late".

## 0.19.11 — 2026-10-16

Machines on AWS can run Ubuntu 26.04

- Machines on AWS can run Ubuntu 26.04, with Docker 29: `runs-on: superci/image=ubuntu26` for a job, or `superci machine update --image=ubuntu26` (and the dashboard's default machine) for every job. Unset, the Ubuntu follows GitHub's `ubuntu-latest`: 24.04 until 19 November 2026, 26.04 from then on. `image=ubuntu24` keeps 24.04 after that. Cloudflare's and Modal's containers stay on 24.04 for now, and a label asking for 26.04 is not sent there.

## 0.19.10 — 2026-10-16

A failed job names its failed steps, and runs send only what changed

- A run from a computer's checkout on a macOS machine no longer fails now and then after unpacking the whole tree: macOS's tar stops reading at the archive's end, and what still fed it was taken for a failure.
- A failed job's summary names the steps that failed ("Failed: Run npm run typecheck"), with `runs create`, `runs wait` and `runs retrieve --tests`: when every test passed and a type-check failed, only "The run ended: failure" said so.
- The tests' totals count those that failed as expected (`test.fail()`) and the flaky ones ("Tests: 0 failed, 65 passed (playwright), of the passed 3 failed as expected, 1 flaky"), also when the list of tests is left out.
- `superci runs create` notes a `--var` or `--secret` value with characters a shell runs (`|`, `;`, `&`, a backquote, `$(`): a step that puts it in a `run:` line runs them.
- `--tests` and `--quiet` keep a test's own bracketed title ("shows the page (old layout)"): only Playwright's time and retry marks are taken off. Two tests alike but for that showed as one line, and a test that really failed, titled `… (issue #25)`, was listed as failed as expected.
- An AWS sign-in is renewed by one SuperCI at a time, as Cloudflare's already was: several commands at once (agents in parallel) each renewed it, AWS took the first renewal and refused the rest, and those took it for the sign-in's end and signed everything out.
- A run from a computer sends what changed since that folder's last run, and says so ("Sending what changed since this folder's last run, 3 minutes ago: 2 files, 0 removed"): each run's changes are kept as a layer on the last run's, eight at most, then all of it again. It sent what changed since the folder's first run, which grew with every edit and read as wrong both ways.
- A run from a computer's checkout on a macOS machine unpacks what changed since a run before: macOS's tar refused how it was asked.

## 0.19.9 — 2026-10-16

Docker pulls sixteen layers at once on AWS

- Docker on AWS machines pulls sixteen of an image's layers at once (it pulled three): a stack of many images, as a local Supabase's, is pulled sooner. Its own settings stay.
- `superci runs create` and `runs wait` say what each job's tests came to at the end with or without `--quiet`, and when a test runner ran no tests (a run that passed having run nothing said so only with `--quiet` or `--tests`).
- A run from a computer's checkout says the line it stopped at, when it stops.
- The dashboard keeps sign-ins made in another terminal while it runs, however many: after it took one in, a second made before its next write was put back as it had been (a second AWS account, signed in from a terminal, was lost).

## 0.19.8 — 2026-10-16

A run from a computer starts its machine while its files are still on their way

- A run from a computer starts its machine while its working tree is still being sent (its checkout waits for the rest), and the machine fetches the tree's parts at once, each into a file: a connection that stalls is dropped after 10 seconds and the part asked for again from its start (one fetch took 69 seconds where the one before took 1). The checkout says how long each part took, and how much of it was the control plane's answer.
- `superci runs create` says how a job's start went once it runs (AWS's answer, the machine switched on, its boot, its runner), and `--dry-run` checks the workflow, its job and the working tree and starts nothing: it started a real run.
- `--tests` reads test runners whose lines are marked by the process they came from (`[slot 2] …`, several at once) apart from one another and adds them up: a failed Playwright test in such lines was missed. A failed job none of whose tests is read as failed says so, with how to get its whole log.
- A job's whole log has every step's lines: a step whose own log never came (its runner did not send one) was left out, with its test results. `--tests` keeps each failure's whole error (an assertion's diff was cut to its first lines), and says when a test runner found no test matching what was asked (Playwright's `file:line` must be a test's first line).
- `superci runs create --quiet` says what each job's tests came to (passed too), each failed test with its whole error, and a job's end after its last lines (some came after it).
- A test runner that ran no tests is said, in a run that passed too (a `file:line` that no longer points at a test, where no tests found is allowed: `[slot 2] Playwright ran no tests.`). `--tests` and `--quiet` list the tests that ran when there are 30 or fewer, a test marked to fail (`test.fail()`) that failed as a pass ("failed as expected", where Playwright marks it ✘) and one that passed when run again as flaky; `runs retrieve --tests` reads passed jobs too.
- A script finds a run's job without reading text: `superci jobs retrieve --run=ID [--job=NAME] --out=job.log`. `runs create` says each job's id, with the command for a failed one's whole log, and with `--json` a failed run gives its jobs and their ids beside `"ok": false` (it gave only the error).
- Cancelling a run from a computer runs a waiting job whose `if` holds after a cancel (`always()`, `cancelled()`) once what it needs has ended, as GitHub does; the rest end cancelled (all waiting jobs ended at once).
- Modal's machines have what GitHub's own runners have and common actions use: xz and zstd, zip, jq, git and a C compiler (setup-zig could not unpack Zig).
- A run from a computer's job on Modal or Cloudflare is told its cache has no entry as GitHub's cache says it, at once (the cache's client asked again five times each way, about a minute for each cache step), and upload-artifact is refused there saying why.
- AWS machines keep ports 50000-59999 for a job's own servers: the machine's own connections took one now and then (Supabase's local stack failed to start on a port in use).

## 0.19.7 — 2026-10-16

Runs from a computer can be cancelled

- A dashboard page asked for often (several tabs open, say) shows what changed within seconds: it showed the reading it had when the page was first opened, for as long as it was asked for every second or two.
- `superci runs cancel ID`, and Cancel run on a run's page: a run from a computer stops as GitHub's Cancel stops one (its jobs not started end; a running one's runner is told to stop, with five minutes for its steps, then its machine ends); a GitHub run is cancelled by GitHub, asked with your App's token.
- The cache's list names a run from a computer's repository (it showed an id such as `local-f34a…`), and `superci caches delete --repo=` takes that name.
- `superci jobs retrieve ID --tests` says where a job's artifacts are when its log has no test results too.
- An organization removed on Repositories says there what is left to do on GitHub (delete its App): it was said only on another page.
- After a move to another control plane, the dashboard stopped answering on its Control planes page (it waited for itself); it shows where everything moved.
- When AWS refuses a sign-in's last step (an account changed on its page midway), its page has Sign in again, which starts over signed out of AWS first (it sent you back to the dashboard).

## 0.19.6 — 2026-10-16

Runs from a computer run steps side by side and call the repository's workflows

- A run from a computer whose job's spot machine AWS took back starts that job again at once, off spot machines, and goes on (it failed before, though its job said it would run again).
- Runners is one list in order: AWS spot, AWS on-demand, Cloudflare and Modal are alike rows, each with jobs at once, a monthly budget and where it starts machines (AWS's on-demand machines now have regions of their own, like its spot ones). Any row can be taken out of the order and put back, its settings kept; `superci runners order` takes out the ones it does not name. The accounts (AWS's own network, Cloudflare's image, removing one) are under Clouds.
- Runs from a computer run a job that calls a workflow of the repository (`uses: ./.github/workflows/x.yml`) as GitHub does: its jobs (`caller / job`), with the inputs and secrets the caller gives (`with:`, `secrets: inherit` or named), and its outputs for the jobs that need the caller. (One of another repository is not run from a computer yet.)
- Runs from a computer run steps side by side as GitHub does: `background: true`, `wait`, `wait-all`, `cancel` and `parallel` groups, refused where GitHub refuses them.
- A GitHub job whose steps ran side by side shows each step's own lines on its page, from its run's logs once the run has ended (until then its lines are in the order they came, and the page says so).
- On AWS and Modal control planes, a job's Raw log opens GitHub's own link again, whatever its size.
- With several workspaces on the computer, dragging Runners into a new order saves it, instead of putting it back as it was.
- With several workspaces on the computer, `superci login cloudflare` and `superci login modal --workspace=ID` open that cloud's sign-in in the workspace named, and a page that leads to a part of another one (Control plane's AWS account, its Permissions) stays in the workspace it was opened in.
- `superci login aws --workspace=ID` with several workspaces on the computer: Continue to AWS goes on to AWS, instead of a page asking which workspace.
- A matrix made by an expression (`${{ fromJSON(needs.setup.outputs.matrix) }}`) is read once the jobs it needs have ended, as on GitHub.
- A job's `timeout-minutes` ends it once it has run that long, and its `continue-on-error` lets the run go on when it fails (the jobs that need it see a success, as on GitHub).
- Runs from a computer read YAML anchors and aliases in workflow files, as GitHub Actions does; a merge key (`<<`) is refused, as GitHub Actions refuses it.
- `superci runs retrieve ID --tests` (and `superci jobs retrieve ID --tests`): each failed job's tests, read from its whole log: the tests that failed, each with its file and error, how many passed, failed and were skipped, and where its artifacts are. It reads what Vitest, Jest, Playwright, pytest, cargo and Go print. For a coding agent: what failed, without reading the log.
- A large log's page is quick: a step's lines are drawn when it is opened, 2,000 at a time (Show more), search looks through the log itself and shows the lines that hold the words, and a finished job's log is kept for its next opens.
- An AWS sign-in that AWS does not finish (seen when the account is changed on its page midway) says so plainly, with the way back to the dashboard to sign in again, instead of AWS's raw error.
- When the control plane's cloud sign-in has ended (AWS ends one after 12 hours), the update card's button signs in first and comes back, instead of an Update that stops on "Sign in with AWS first".
- Runs first in the dashboard: Overview lists the latest runs, and its first figure counts runs, with their jobs beside it (from a control plane on 0.19.6, which also counts the runs of the jobs it kept from before, once, in its upkeep; jobs until it is updated). The sidebar's Jobs is Runs, its Runs tab first.
- A job sent on-demand by the AWS account's spot limit says when machines SuperCI had just ended still counted ("machines AWS was still ending count too"): AWS counts a machine for a minute or two after its job ends.

## 0.19.5 — 2026-10-15

AWS machines above 64 CPUs come in each family's own sizes

- A job on AWS says the CPUs of the machine it got: one that asked for 128 on c8a (which has no 128-CPU size) got a 192-CPU c8a.48xlarge, and said 128.
- AWS machines above 64 CPUs are asked in each family's own sizes: the 128-CPU size where a family has it (c7a, m7a, r7a, and the families with a local disk), and no size a family lacks (c7g, m7g and r7g end at 64; c6id, m6id and r6id at 128).

## 0.19.4 — 2026-10-15

A finished job's whole log, whatever its size

- A finished job's page shows its whole log, whatever its size: a GitHub job's from GitHub, a run from a computer's from the bucket. It read only the last 1 MB, so a large log's first steps looked empty. A log that is still cut (a running job's, or one from a control plane older than 0.19.1) says so.
- `superci jobs retrieve ID --out=FILE` says when the control plane gave only the end of a log, instead of keeping that as the whole.
- `superci runs create --quiet` prints how each step went and the last lines of one that failed, not every line: for a coding agent, whose every line read costs. `--detach` says the run's id and ends; `superci runs wait ID` follows it. Every run now ends with its steps' results and times, its machine and what it cost.
- A run from a computer's page in the dashboard lists its artifacts, each a download.
- A job's whole log, whatever its size: `superci jobs retrieve ID --out=FILE`, and the dashboard's Raw log, take a run from a computer's from its pieces in the control plane's bucket, and a GitHub job's from GitHub (4 MB at most before).
- Windows machines say how their start went (boot, start-up script, the runner), try the runner's addresses at GitHub before starting it, and send its lines as they are written, as Linux machines do.
- AWS's limit on CPUs at once is asked for more of from one button, with spot and on-demand apart, each with its limit now.
- `superci projects list` without GitLab says so; amounts with nothing spent say 0, not -0.
- A run from a computer says why a job failed when no machine began it ("Cloudflare did not start a machine for it, three times"), and a job ended for running past its longest time says so, there, in `superci jobs retrieve` and in the dashboard.
- A job that ran and failed is no longer said to have not started, on the Jobs page and on its page.
- Saving the default machine returns to Workflows, where it is set. `superci runners update CLOUD --enabled=false` is refused for a provider other than aws-on-demand (it did nothing): another is removed with `superci runners delete CLOUD`.

## 0.19.3 — 2026-10-15

Runs from a computer no longer go quiet mid-run

- `superci runs create` no longer goes quiet: after a burst of lines GitHub's runner did not send as fast as they came, 0.19.0 waited for the step to end before it printed more of it, minutes for a long step. What was dropped is now filled from what the machine sends of the step's own log every two seconds, and the lines go on as they come; the few the runner still holds come when the step ends, said as such.
- A runner's lines are kept as they come, with nothing else read or written each time (each post of a hundred lines rewrote the job's whole record).
- `superci jobs retrieve` shows a step still going from what its machine sent of the step's log, not only the lines the runner sent as it went.
- The ids of runs from a computer are below 2^53, so GitHub's actions print them whole ("Artifact download URL" had the run's id rounded).

## 0.19.2 — 2026-10-15

Runs go on when a cloud sign-in has ended

- `superci runs create` and `superci caches delete` go on when SuperCI's cloud sign-in has ended, or another account is signed in: they need only this computer's key with the control plane it is kept for, as looking at jobs, runs, usage and artifacts already did. (AWS ends its sign-in after twelve hours, and when you sign out of the AWS console to sign in to another account.) Changing a control plane's settings still needs a sign-in to the cloud account it runs in, and says so.

## 0.19.1 — 2026-10-15

A GitHub job's lines show while it runs

- A GitHub job's page shows its lines while it runs. GitHub gives a job's log only once it has ended; its machine now sends what the runner writes of each step as it goes (every two seconds, in the pieces the runner writes them), kept in the control plane's bucket until GitHub's own log is there. A step that writes little shows its lines when it ends.
- Runs from a computer send only what changed since the working tree this computer last sent whole (kept in the control plane's bucket as a base): a few files' worth instead of the whole tree, for an agent that runs the tests after each edit. The machine puts the base in place, then the changes, and removes what was removed. A base gone (the bucket keeps it up to a month), or changes of half the tree or more, and the whole tree is sent again.
- A job's log is given up to 4 MB (1 MB before) by `superci jobs retrieve --bytes` and the dashboard, and a GitHub job's Raw log comes whole, from GitHub itself, whatever its size.
- A control plane on Modal keeps each kind of record in a Dict of its own, so looking up one kind no longer reads every record; what it kept before is moved over by itself.

## 0.19.0 — 2026-10-15

Records kept by kind, so busy CIs stay fast, and logs shown in steps

- `superci runs create` prints every line of a run's jobs. GitHub's runner sends its lines as it goes only as fast as it can, holding 1,024 at most and dropping the rest, so a job that printed a lot (an e2e suite's 5,000 lines) was cut short though it passed. Each step's whole log, which the runner sends when the step ends, is now kept (in the control plane's bucket, where there is one) and what was dropped is printed from it, in order. The dashboard's log of such a job is the whole one too.
- The control plane keeps its records apart by kind (on AWS, a DynamoDB partition for each), so one kind's traffic never slows another's; what an earlier version kept is moved over by itself, a little at each minute's sweep, with nothing to do.
- Starting a machine, the minute's sweep and the dashboard read only the jobs still going and each day's totals, not every job ever kept, so they stay as fast with a year of history as with a day's. Spend, limits and usage come from each day's totals.
- Records end by themselves: a job's 90 days after it ends (about two months before), its lines and logs after two days, a machine's start record with its job, cache entries with their pieces in the bucket.
- A job's log in the dashboard is in steps, as GitHub shows one: how each step went and how long it took, its lines numbered and in colour, a step's errors and warnings marked and counted, the step running (or the one that failed) open. A GitLab job's steps are its sections, by GitLab's own headings. While the job runs the log reads on by itself and adds what is new where you are, rather than drawing the page anew (which put the log back at its top). Search it, show each line's time, or take the raw log.
- A runner of GitHub's whose first connection GitHub refused waited 30 s before it tried again (GitHub's runner waits that long), so its job started half a minute late. The machine now tries the runner's addresses at GitHub first, every second, beside reading the runner's files, and starts the runner once they answer: a refusal costs as long as it lasts. A job's start says so ("GitHub refused the first connection; reachable after 3 s"). The start-up script also leaves out its explaining lines, so it stays well within what AWS takes.
- `superci status --json` says how the control plane's store stands (`store`: its jobs indexed, nothing left in an earlier layout).

## 0.18.2 — 2026-10-14

Overview covers 24 hours, 7 days or 30 days

- Overview's figures cover the last 24 hours, 7 days or 30 days (a switch on the card), counted by the control plane over every job it keeps, not from the latest fifty: jobs, machine minutes beside the minutes GitHub or GitLab would bill (each job rounded up to a minute), the wait for a machine, and what they cost beside what the code host's own runners of the same sizes would have charged, with what that saved. `superci usage retrieve --period=day|week|month` says the same. The page waits in the same shape while it loads.
- A run from a computer with a working tree of many MB failed before it started: the tree went into the control plane's DynamoDB table, which writes only so much a second, and DynamoDB refused it ("ThrottlingException"). The tree now goes into the control plane's bucket in one piece, as a build service takes its source, and its machine fetches it from there; a tree may be 1 GB packed (150 MB before). A control plane with no bucket takes it as before.
- The control plane on AWS asks DynamoDB again when it says it is too busy, waiting a little longer each time, as AWS's own tools do, rather than fail at once.

## 0.18.1 — 2026-10-14

Artifacts of runs from a computer can be fetched to the computer

- What a run from a computer's jobs keep with `upload-artifact` can be fetched to the computer: `superci artifacts list --run=ID` names them, `superci artifacts retrieve NAME --run=ID [--out=DIR]` unpacks one, as `download-artifact` would. With a key that only reads too.
- A key for coding agents has no limits of its own: its jobs keep to the control plane's, as every job does (the largest machine, what may be spent in a month and a day). `superci keys create agent --runs` takes no `--max-cpu` or `--daily-usd`; a key made by 0.18.0 is no longer taken, so make it again.
- `superci runs create` against a control plane older than 0.18.0 says to update it, rather than that the control plane has nothing there.

## 0.18.0 — 2026-10-14

GitHub's cache, kept in your own AWS account

- GitHub's cache, kept in your own AWS account: each region your machines run in gets a bucket of the control plane's, and a free S3 endpoint in its network, so a cache never leaves your account and never goes over the internet. Nothing in your workflows changes: `actions/cache`, the setup actions' caches, Docker's `type=gha` and the rest reach it as they reach GitHub's. On a 16-CPU machine a 4 GB cache saved in 10 s and was back in 11 s (GitHub's own: 12 s and 21 s).
- Each machine runs `superci-cache`, which holds no keys: for every lookup and save it asks the control plane with the job's own token, and the control plane checks it against GitHub's keys and signs links to the bucket that each do one thing. A job reads and writes what GitHub would let it: a pull request reads its own branch's caches, then its base's and the default branch's, and writes only its own.
- On unless turned off, and what it keeps is yours to set (Settings → Cache, or `superci caches update --enabled=false --size-gb=25 --days=7`): each repository 25 GB, the least recently used going first, and an entry unused for 7 days goes. An entry saved 30 days ago is saved anew whatever its use, and the bucket removes anything older than 32 days by itself.
- `superci caches retrieve` says what each repository keeps, `superci caches list --repo=OWNER/NAME` its entries (key, branch, size, last use), and `superci caches delete --repo=OWNER/NAME [KEY] --confirm` takes them out; Settings → Cache clears a repository with a button.
- Caches saved at GitHub before are used until they age: a lookup not found in your bucket is asked of GitHub. When the control plane cannot be reached, jobs use GitHub's cache as before. Artifacts of GitHub's jobs stay at GitHub.
- Turbo's, Nx's and Bazel's remote caches go to the same bucket, with nothing to set: each machine tells them where (Turbo and Nx in the runner's environment, Bazel in its system-wide settings), and a workflow's own settings still come first (a Vercel token goes on to Vercel). They carry no GitHub token, so what they may read and write is what GitHub said of the job: its branch's to write, then the default branch's to read; a branch never writes where the default branch reads.
- Windows machines on AWS use it too, and GitLab jobs on AWS keep GitLab's own cache there (GitLab's runner is pointed at it, as S3), by project and by the branch GitLab said the job runs for.
- The control plane's role may read, write and remove what is in its own buckets (`CacheBucket`); the bucket and the endpoint are made by the dashboard with your sign-in, beside each region's network. Machines on Cloudflare and Modal keep using GitHub's cache.
- Runs from a computer: `superci runs create --workflow=.github/workflows/ci.yml` runs a workflow's jobs as GitHub would run them, each on a machine as any job of your control plane's, with the working tree as it is on your computer and nothing pushed. What git tracks and the new files it does not ignore go along (an ignored `.env` stays behind), through your control plane: no new resource or permission in your cloud. It is kept there only until the run's jobs have fetched it. GitHub's own runner runs the steps, as in CI: actions, service containers, expressions, step outputs.
- What GitHub would give such a job and cannot here is given on the command line: `--secret=NAME=VALUE` (hidden in the job's lines as GitHub hides secrets, and not kept once the job has ended) and `--var=NAME=VALUE`; `--event=pull_request` when the workflow does something else for one. There is no `GITHUB_TOKEN` and no OIDC.
- Their jobs use the cache as CI's do: they read the caches of their branch and the default branch (what GitHub's jobs saved), and write a scope of their own, so a run from a computer never changes what CI finds. Their artifacts are kept in the same bucket for as long as the run (a day): `upload-artifact` in one job and `download-artifact` in the next work as on GitHub.
- As GitHub runs them: each combination of a matrix is a job of its own, on the machine its `runs-on` says; a job starts once the jobs it `needs` have ended, runs if its `if` holds (by default, if they all succeeded), and knows their results and outputs. `--job=NAME` runs that job and those it needs.
- The command waits for the run and prints its jobs' lines; it fails when the run does. Its jobs are listed with the others (`superci jobs list`, Runs), with their machines and their cost.
- A key for coding agents: `superci keys create agent --runs` makes a key that starts such runs and changes nothing else, within limits (`--max-cpu=16` CPUs a job, `--daily-usd=10` of machines a day, three runs at a time). With it and your control plane's address, `superci runs create` works with no sign-in.
- Each run (a workflow run on GitHub, a pipeline on GitLab, a run from a computer) has a page too: how it stands, how long it took, what its machines cost, the job it waited for last, and its jobs, each opening its own page; GitHub's or GitLab's page of it is a button there, with its logo. A job's page opens its run's.
- A GitLab job that ran and failed is said as failed by itself, as a GitHub job is, not as a job SuperCI could not start. Its time is GitLab's own, from when it began to when it ended (a job a sweep first saw could show 0 s).
- Each job has a page in the dashboard: how it stands, its machine and cost, how its start went step by step, and its log, looked at again every few seconds while it runs. Its page at GitHub or GitLab is a button on it; a run from a computer, which has no such page, is followed there.
- A GitLab job whose event GitLab never sent still gets its machine: every three minutes the control plane asks GitLab for the waiting jobs of the projects that send theirs here, as it already asks GitHub, and it asks GitLab how a job went when its events do not come.
- A job started by the minute's sweep (one GitHub or GitLab never told of, one that waited for room) got a machine without the control plane's own links: no spot notice, no start report, no cache. It has them now.
- Two SuperCIs on one computer (the dashboard and a command) could renew the Cloudflare sign-in at the same moment, which ended it. One renews it at a time now, and the other takes what it renewed.
- A job no longer lands on a larger machine than it asked for when its first choice has no spot machine. In 0.17.0 the one request for the other pools also held larger sizes, and AWS, going by what it has spare, often gave one of those: a 2-CPU job on a 4-CPU machine, at twice the price. Larger sizes are now asked only after every pool of the size asked for said no.
- Not yet: a call of another workflow, a matrix made by an expression. `actions/checkout` puts the working tree in place as one commit; another repository is not checked out.

## 0.17.0 — 2026-10-14

Spot pools asked all at once, and slow runners say why

- When the first choice has no spot machine, the others are asked in one request. Asked one by one, each pool (a machine type in a zone) that had none cost most of a second: a 64-CPU job with fifteen pools waited twelve to fifteen seconds for AWS to say no to all of them. One request for "any of these" answers in about three seconds whatever their number. AWS gives the machine from the pool with the most to spare, so the one least likely to be taken back. That is often an older machine type, and a job is over sooner on a newer one: the pools as fast as the first choice are asked first, and the slower ones in a second request only when none of those has a machine. The first choice is still asked by itself (about a second when it has a machine). A job's start says so: `no spot m8a.16xlarge; r8a.16xlarge in us-east-1d, AWS's choice of 14 pools`.
- This asks four more permissions of a control plane's AWS role: to ask for a spot machine from several pools at once, and to make, use and remove launch templates tagged as its own (AWS takes such a request's machine from a launch template; one is made for the job and removed again). A control plane in AWS gets them when it is updated. One in another cloud that starts AWS machines gets them on the dashboard's Permissions page or with `superci planes allow`. Until then pools are asked one by one, as before.
- GitHub and GitLab are answered before the machine is asked for (control planes in AWS). They wait ten seconds for an answer and count the event as failed after; with spot machines scarce, asking took longer, and such events showed as failed in `superci deliveries list` though the job got its machine. The job is claimed, the event answered, and AWS asked right after.
- A runner slow to reach GitHub says why. When a machine's runner takes more than ten seconds to listen for a job, the machine sends what the runner logged meanwhile: each wait of two seconds or more with the line before and after, and its warnings and errors. `superci jobs retrieve ID` shows it under the job's start, and `--json` has it as `start.runner_log`.
- A job cancelled as it is queued gets no machine. GitHub sends a job's events side by side, and the end of a job cancelled at once (a newer push took its place) can arrive before its start: the start then gave it a machine that sat idle until a sweep. The same for GitLab. A GitLab job cancelled while its machine is being asked for now gets none, or has the one AWS has just given ended at once with its runner removed (before, the machine idled for up to eight minutes).
- A job's record is written only over what was read of it. Requests run side by side (an event, a sweep, a machine), and one could hold a copy for seconds while it waited on AWS and write it back over what another had written meanwhile. A record that ended in between now stays ended, and a machine the older copy got since is ended. The tests cancel a job, start it and end it at every step of a start and of a sweep in turn.
- A Cloudflare sign-in that expired no longer stops everything. Signed in to AWS and Cloudflare, with Cloudflare no longer renewing its sign-in, every command that looks for control planes failed, also for a control plane in AWS. Now that sign-in is forgotten and said once (`superci planes list` adds a line, the pages show a notice with the button to sign in again), and what the other sign-ins reach goes on. What needs Cloudflare says to run `superci login cloudflare`. Updating a control plane whose runner agent is in Cloudflare updates the control plane and says the agent was left out. The same when Modal no longer takes its token.
- Update your control plane for these.

## 0.16.10 — 2026-10-14

Every spot pool is asked before an on-demand machine

- Every spot pool is asked before an on-demand machine. One request to the control plane asks twelve pools (a machine type in a zone) at most; a job with more to ask, three families in five zones, went on to an on-demand machine with three pools never asked. It now goes on with the rest a second later, and only then on down your order. A pool that had no machine within the last minute is not asked again, by that job or by another queued beside it: two jobs queued together no longer ask the same ten pools each.
- A zone AWS does not offer a machine type in is asked once, then not again for a day (each such request took most of a second, and came before the zone that had the machine).
- A machine for a job cancelled before any runner took it is ended at once. Its runner is taken back from GitHub first, which GitHub refuses while a runner is running a job, so a machine that was handed another job a moment before is left alone. Before, it waited for a sweep, up to two minutes on. A job cancelled while its machine is still being asked for gets none, or has the one AWS has just given ended in the same breath: a 64-CPU machine started that way had cost eight cents for nothing. Update your control plane for these.

## 0.16.9 — 2026-10-14

Labels are key=value pairs, the same keys everywhere

- Labels are written as key=value pairs. `runs-on: superci` is the default machine. A label that says a machine says it after its name, one `key=value` for each thing, in any order: `runs-on: superci/cpu=8/arch=arm64`. The keys: `cpu`, `ram`, `disk`, `disk-speed`, `disk-iops`, `arch`, `os`, `gpu`, `family`, `scratch`, `provider`, `spot`. Numbers have no units (`ram=32` is 32 GB). Each thing has one way to be said.
- The same keys everywhere. `superci machine update` takes each of them as a flag (`--cpu=8`, `--spot=false`, `--scratch=ramdisk`, `--family=m8a+r8a`; `--KEY=default` leaves one to each provider's standard again), and the label picker on Workflows writes them. The default machine's box reads "No spot machines". `--disk-speed` takes a number (125 is what AWS includes).
- `spot` is one key: `spot=false` for a job that must never be on a spot machine, and `spot=true` in a label undoes a default machine that says never.
- `scratch` is one key, for where what a job writes most is kept: `scratch=ramdisk` or `scratch=localdisk`. One or the other. A machine that has a disk of its own now uses it without being asked (a label naming such a family, `family=m8id`); `scratch=localdisk` asks for a machine that has one.
- `family` names the AWS machine families a job must have: `superci/cpu=32/family=m8a`, or several (`family=m8a+r8a`). Only those are asked for, spot and then on-demand as your order says: for a job that should always have the newest machines, whatever the day's prices. A family says its architecture (`family=m8g` is arm64).
- What does not go together is said at once, on the job's page: a key no label has (with the keys there are), a key said twice, a value out of its range, `arch=x64` with an arm64 family, `scratch=localdisk` with a family that has no local disk.
- A job's start is kept, step by step, so a slow one can be seen for what it was. `superci jobs retrieve ID` says how long each part took: GitHub telling SuperCI of the job, AWS giving a machine (every request and its answer: "no spot m8a.8xlarge in 6 zones; m7a.8xlarge in us-east-1a"), the machine being made, its boot, its disk and Docker, the runner's files read from the image, the runner reaching GitHub, and GitHub giving it the job. With `--json` a job has `start`, with each step in milliseconds. The machine says its own part to the control plane, with a link only it has. Before, a job kept when it was heard of, when its machine was asked for and when it began, and nothing between. Update your control plane for it.
- A spot machine is asked for where it costs least for the speed it gives. Every candidate type's price in every zone is read at once, and pools are asked from the least price up, a newer generation counting as a fifth faster than the one before (a job on it is over sooner). Before, the first type was asked in every zone, then the second: on a day when the newest type had no spot machine anywhere, every job spent seconds learning so, and then took the next in a fixed order, though another cost less. A zone AWS does not offer a type in is not asked for it. On-demand machines are asked for in the types' own order, as before.
- A job whose machine was not the first choice says so in its row: "Not the first choice: AWS had no spot m8a.8xlarge". Which machine type a job gets changes how long it takes and what it costs, and only the type was shown.
- A job says the disk it had. Its row and `superci jobs list` have the disk's speed beside its size when it is above what AWS includes ("32 CPU · m7a.8xlarge · 120 GB disk at 1000 MiB/s"), and "RAM disk" or "local disk" when its label asked for one. With `--json` a job has `disk`: its size, speed, IOPS, and whether its files were in memory or on a local disk. Before, only the size was shown, and the speed had to be measured inside the job.
- A job with `scratch=ramdisk` or `scratch=localdisk` keeps the disk speed AWS includes, at no extra price: its writes go to memory or to the local disk, and the faster disk was paid for and barely used. A speed said in the label or on the default machine is still given (`superci/cpu=32/scratch=ramdisk/disk-speed=500`). Update your control plane for it.

## 0.16.8 — 2026-10-13

AWS disks as fast as their size, and jobs with their files in memory or on NVMe

- A machine's disk on AWS is as fast as its size deserves. Every disk had the speed AWS includes, 125 MiB a second, whatever the machine: a 32-CPU machine wrote no faster than a 2-CPU one, and a job that pulls Docker images or runs a database waited for its disk. The speed now follows the machine: 31.25 MiB a second for each CPU, up to 1,000. That is 250 on 8 CPUs, 500 on 16 and 1,000 from 32; the standard 4-CPU machine keeps what AWS includes, and costs what it did. Measured on real machines: sixteen copies of a 300 MB database made in 14 seconds on a 1,000 MiB disk where it took 110, a database's first start in 3 seconds where it took 26, and 6 GB of Docker images pulled in half the time at twice the speed. Update your control plane for it.
- What it costs is in each job's price: $0.007 an hour on 8 CPUs, $0.021 on 16, $0.055 from 32, a twentieth to a tenth of a spot machine's price. The default machine's Disk speed sets it for every job: Standard keeps what AWS includes at no extra price, a number gives every machine that speed (250 MiB a second on the standard machine is $0.007 an hour). In commands: `superci machine update --disk-speed=125`, `=250`, or `=default` to put it back.
- A label can say the disk's speed for one job: `superci/cpu=8/disk-speed=1000`, and `superci/disk-iops=6000` for IOPS (125 to 2000 MiB a second, 3000 to 80000 IOPS; SuperCI keeps them within what a disk of that size takes).
- `superci/scratch=ramdisk`: Docker's files, the job's work folder and /tmp in memory, for a job whose many small synced writes (databases, test set-up) no disk speed helps. They count as memory, up to three quarters of the machine's: ask for it on a machine with memory to spare. AWS, Linux.
- `superci/scratch=localdisk`: a machine with an NVMe disk of its own (AWS's `d` families: m8id, c8id, r8id, and m8gd on arm64), with the same folders on it. Ten times the small synced writes of a disk AWS attaches; for writing a lot at once a small machine's is no faster. Nothing on it outlives the machine. AWS, Linux.

## 0.16.7 — 2026-10-13

A job on AWS has the disk it was given

- A job on AWS has the disk it was given. The volume had the size asked for (60 GB, or what a label like `superci/cpu=8/disk=120` says), but the root filesystem stayed at the image's 29 GB, 18 of them used: a job had 11 GB free whatever it asked for, and a large one ran out of space. The machine now grows its root filesystem to the whole disk before the runner starts (under a second), on GitHub's and GitLab's jobs alike, and the C: drive on Windows. Update your control plane for it; a step that grows the disk by hand is no longer needed.
- A job run again after AWS took back its spot machine, in an account whose on-demand limit is too small for it, goes back on a spot machine. Before, it was kept on on-demand, where a machine larger than that limit can never start: it waited and then failed, while the spot limit it had just run under was free. The job says so: "On a spot machine again: an on-demand one does not fit your AWS account's on-demand limit".
- A job with no spot machine to be had now, whose on-demand machine the account's limit refuses, waits for a spot machine. Before, it was tried twice more and failed.
- A job waiting at the account's limit said "in use by 1 of your job there; it starts when one ends" when nothing of yours was running: the one counted was a machine that had ended a moment ago, which AWS counts a little longer. It now says that, and is tried again.
- A job on an on-demand machine because it was run again after a reclaim says "On-demand: run again after AWS took back its spot machine" (it read "AWS had no spot machine for it").
- A job's row has its disk beside its machine when it is not the standard 60 GB ("32 CPU · r8a.8xlarge · 120 GB disk"), in `superci jobs list` too.

## 0.16.6 — 2026-10-13

Runs: a workflow's jobs together

- Runs. The Jobs page has a Runs tab: a workflow's jobs together (on GitLab, a pipeline's), with how the run stands, how long it took from its first job queued to its last one over, what its machines cost together, and the job that was over last, the one the run waited for ("Last to end: E2E (1/2), 6m 12s after 1m 5s waiting for a machine"). A run or a job run again is its own row ("attempt 2"), for jobs from this version on. Only the jobs SuperCI ran are counted. In commands: `superci runs list` and `superci runs retrieve ID` (with `--json`).
- A control plane in AWS tries again within seconds. A job waiting for room, and a start AWS refused that is tried again, waited for the next minute's sweep; the control plane now asks itself for one twenty seconds on. Update your control plane for it (the update gives it leave to call itself, and nothing else).
- An AWS account that is its organization's management account is said so under AWS account, with signing in to another: it is easily picked by mistake where AWS lists the sessions.
- A project of AWS's new sign-up whose region does not have the runner image yet no longer reads "Everything SuperCI does works there" beside the step that comes first: it says the image is copied in first, and the Copy the image button says it is needed before Set up and takes about ten minutes.

## 0.16.5 — 2026-10-13

Spot jobs end cleanly when AWS takes their machine back

- A job on a spot machine AWS is taking back has what is left of AWS's two minutes to end by itself. Its runner is stopped twenty seconds before the machine goes (forty on Windows), and only if the job is still going. Before, the runner was stopped the moment the notice came: a job a minute from its end failed and was run again, where it now passes. A job with longer to go fails as before, and is run again once its run has finished.
- Several jobs queued at once, in an AWS account that AWS lets ask for few machines in a moment (a new one): four of five went to on-demand machines, at about twice the price, with nothing said of why. A spot request AWS refuses for its rate is now asked again for the same pool after a wait, in place of the whole launch starting over (which spent more requests and was refused again). One still refused after its waits goes on-demand as before, and the job says so: "On-demand: AWS refused the spot request for its rate (many machines asked for at once)".
- A spot pool (a machine type in a zone) that had no machine, or took one back, is asked last for a quarter of an hour. Each job of a burst no longer spends a request on it, and the job run again after an interruption is not followed by the next job into the same pool.
- The job list names each machine's row by the job it ran. GitHub gives a waiting job to any idle runner with its label, so jobs queued together run on each other's machines; a row was named by the job its machine was started for, and showed "E2E (2/2)" failed when it was "E2E (1/2)" on GitHub. The row's link and `superci jobs retrieve` go to that job too.
- The rows of the Limits card on Runners begin at the card's edge (they kept an empty place for a handle they do not have).
- A finished job is said by how the job itself ended: Passed, or Failed when its own steps failed (a test, a build), as GitHub said. Before, every job a machine had run to its end read "Done", in green, whether its tests passed or not. Jobs from before the update keep "Done": how they ended was not kept. In `superci jobs list` the same (`passed`, `failed`), and `--json` has it as `ended` beside `state`. Update your control plane for it.

## 0.16.4 — 2026-10-13

The dashboard's tab has your organization's picture

- The dashboard's tab has an icon: your GitHub organization's picture when the workspace has one, SuperCI's mark otherwise.
- The AWS account section reads as what it is. An account its organization keeps to some regions, with everything else allowed, says where SuperCI works ("SuperCI works there in N. Virginia") in place of "Restricted: some of what SuperCI does there is refused". The Runner image row says where the image is; a region the account may also use that lacks it is no warning, and has "Copy into Stockholm" beside it (before, the image could only be copied in from a terminal once a control plane was set up). A provider's region list says where to copy it in.
- An AWS sign-in that AWS ended early is seen as that. A sign-in lasts as long as the AWS session it was made from, twelve hours from when that session began; one made from a session eleven hours old has an hour. AWS then answered "expired" to ordinary calls before SuperCI went to renew, and the pages showed that as it came ("Not read: ExpiredToken…") and the AWS account section read "Nothing refused" with nothing known. Now the sign-in is renewed or, when it is over, the pages say so with Sign in again; and a look AWS did not answer is said as "Not known", never as an account with nothing refused. The page before AWS's sign-in says which session to choose.
- The GitHub App made for an organization is named after your CI and the organization, and nothing else: "AcmeCI acme" in place of "AcmeCI acme x1y2z3". It is what owners read among their Apps, and what a job run again by your CI says ran it. Should GitHub say the name is taken (an App of yours from before, never deleted there), another name typed on GitHub's page does as well. Apps made before keep their names.
- A GitHub App renamed on GitHub keeps working in the dashboard: the control plane asks GitHub for the App's address as it is now, and the links to the App (install it, its settings, its permissions) follow within ten minutes. Before, they went to the address the App was made with.

## 0.16.2 — 2026-10-13

What an AWS account allows is read again as pages open

- What an AWS account allows is asked again each time a page that shows it is opened (when the last look is older than twenty seconds), beside the page: a change made in AWS shows within seconds. Before, it showed up to ten minutes later. The AWS account section also has Refresh.

## 0.16.1 — 2026-10-13

Removing SuperCI from a region-limited AWS account leaves nothing behind

- Removing SuperCI from an AWS account whose organization keeps it to some regions no longer reports "its machines' network" as left behind for the regions it may not use (nothing could be made there), with AWS's refusal in full.
- A control plane deleted from AWS no longer leaves its log behind: the function's last lines could make the log anew after it was deleted.

## 0.16.0 — 2026-10-13

Daily limits, and a budget in your AWS account itself

- Daily limits, beside the monthly ones on Runners (the card is now called Limits): for everything, and for the AWS account. A day that runs away stops that day (UTC). In a terminal: `superci limits update --daily-usd=N` and `superci accounts update aws --daily-usd=N` (`none` lifts one).
- A budget in the AWS account itself, for the account's monthly limit: in the AWS account's limit dialog, "In AWS itself" is nothing, "AWS emails me at 80% and 100%", or "AWS emails me, and stops new machines at 100%". AWS counts the account's real bill, all of it and hours late, so it covers what SuperCI's estimate misses. In a terminal: `superci accounts update aws --aws-budget=emails|stops|none --email=ADDRESS`. It is made, changed and removed with your sign-in; the control plane gets no permission for it, and a budget of your own is never touched. Changing the limit changes the budget with it; removing AWS runners or the control plane removes it.
- With "stops", at 100% AWS puts a rule on the control plane's role that refuses new machines, and takes it off when the next month begins. A job refused by it fails on GitHub at once saying so ("AWS's budget for this account reached its limit and stopped new machines there"): the rule lets through one kind of machine, the small one that tells GitHub why a job was refused, and no job's own machine is ever that kind. Nothing is reported as a missing permission, and the account's row says "Stopped by AWS's budget" with Lift (`--aws-budget=lift`). Raising the limit lifts it too.
- Where your AWS account holds its own copy of the runner image (a region the image is not published in), SuperCI says when its maker has a newer build out: in the AWS account section, with "Copy the new one in", and in `superci images list`; `superci images update REGION` copies it in. Jobs start from the older copy until the new one is there, and the older one is then removed.
- A deploy that stopped partway and is given up ("Choose another place") removes what it had made in AWS. Before, its role stayed behind.
- A machine type a region does not have is no longer asked for with every job (about a second each time, and a spot machine's zone was then not chosen by price): the region is asked once what it has.
- A runner is named by your CI's name where developers read it (a job's log on GitHub, GitLab's runner list): `acme-ci-<id>-<job>` in place of `superci-<id>-<job>`. A CI given another name names its next runners by it.

## 0.15.0 — 2026-10-13

SuperCI works with AWS accounts that do not allow everything

- AWS accounts that do not allow everything. SuperCI now looks at what an AWS account allows before it sets anything up there: which regions, whether spot and on-demand machines may start, how many CPUs at once, and whether the image jobs run on is in each region. It asks with reads and dry runs: nothing is made or changed by looking. Then it works with what it found. Nothing has to be changed in AWS to use SuperCI.
- What it found is an "AWS account" section on the Control plane, set-up and Add runners pages, for every account, and `superci accounts retrieve aws` in a terminal (`superci accounts list` lists the accounts signed in to). A refusal says whose rule it is: a policy of your AWS organization, named, or the permissions of the role signed in as. Where regions are chosen, one the account cannot use is shown and cannot be picked, with why. A deploy to a region the account cannot use is refused in plain words before anything is made.
- A project from AWS's new sign-up, which AWS keeps to one region and allows no spot machines until its advanced features are activated, is recognised and set up in its region.
- Where an account's AWS organization allows no spot machines, a job goes to an on-demand machine at once and says why: "On-demand: your AWS organization does not allow spot machines". Before, such a job failed. The refusal is remembered for ten minutes, so each job does not ask again, and AWS's spot provider on Runners says "not allowed" in place of "ready".
- The image jobs run on is not published in every region (not in Stockholm or Canada). Where it is missing, the set-up page offers to copy it into your account first, then sets up: about ten minutes, and about $1.50 a month for the copy's storage. In a terminal: `superci images list`, `superci images create REGION` and `superci images delete REGION --confirm`. Before, a control plane set up in such a region could start no job.
- Monthly limits, on Runners: one for everything (all providers together: at it no job starts until next month or a higher limit) and one for the AWS account (its spot and on-demand machines together: at it jobs go to the providers of other accounts). Each row shows what was spent this month. In a terminal: `superci limits update --monthly-usd=N` and `superci accounts update aws --monthly-usd=N` (`none` lifts one). A job refused at a limit fails on GitHub saying so. Update your control plane before setting one.
- Commands: a cloud or a code host is no longer a command of its own. `superci connections list`, `create github OWNER`, `create gitlab --url=…` and `delete` take the place of `superci github` and `superci gitlab`; `superci deliveries` takes the place of `superci github_deliveries`, and `superci projects` of `superci gitlab_projects`.
- With several workspaces and none named, the dashboard opens on the workspace it showed last (before: on the list of them); the switcher leads to the others. After switching workspace, the sidebar's links stay in it (before: the next press went back to the workspace the page was opened with).
- A job's machine is called by your CI's name, the repository and the job in AWS's console (`acme-ci-web-42`), in place of the control plane's id.
- A deploy that stopped offers "Choose another place" beside "Try again".
- Fixes: a finished set-up step no longer fills the screen; a page that refreshes itself leaves an open dialog, and a field being typed in, alone; just back from GitHub, the Connect button says it is connecting until the control plane has the App; a control plane that misses one answer is asked again before the page says "Not answering".

## 0.14.0 — 2026-10-12

Workspaces: several CIs looked after from one computer

- Workspaces: several CIs looked after from one computer, each apart from the others. A workspace has its own sign-ins to its clouds, and through them its own control plane, runners, repositories and settings. Nothing of one shows in another, and signing out of one leaves the others signed in. With one workspace nothing changes and nothing needs naming.
- The name at the top of the dashboard's sidebar is the switcher: your workspaces, each with its GitHub organization's picture once one is connected (GitLab's logo for GitLab), and "New workspace…", which asks what it is called (AcmeCI) and opens a clean first screen. The first control plane set up there gets that name. One dashboard serves them all; a page's address says which workspace it is of, so two tabs can show two. A sign-in comes back to the workspace that started it. The picture also stands beside the name at the top; it is asked for from GitHub when the dashboard starts and once a day, so a logo set there later shows by itself.
- A workspace has an id, made from its name (Acme CI: `acme-ci`): what commands take. Settings shows it, with Change, and, when there are other workspaces, "Remove this workspace": it is signed out and forgotten on this computer, and nothing in its clouds is deleted.
- Commands: `--workspace=ID`, or `SUPERCI_WORKSPACE=ID` for a whole terminal. With several workspaces, a command that names none stops, with nothing done, and lists them; an id that is none of them stops it too. Nothing picks one for you. `superci leave` takes the workspace from the command itself, never from the variable. `superci workspaces list`, `create NAME`, `update ID --id=NEW` and `delete ID --confirm`; `superci dashboard` with several and none named opens on the list of them.
- Sign-ins are kept by workspace, in `~/.superci/workspaces/ID/sign-ins.json`; the first workspace is `default`. A sign-in kept by an earlier version (`~/.superci/sign-ins.json`) is not read: sign in again (`superci login`), or move that file to `~/.superci/workspaces/default/`. Your control plane and runners are not affected.
- The switch between light and dark is gone: the dashboard follows your system's setting.
- Every dialog has one look, the one the Switch workflows and Connect GitHub dialogs had. A dialog opens with its field ready to type in, or with nothing marked.
- Inside one workspace, a sign-in to AWS adds an account beside the ones signed in to (the set-up page offers "Another AWS account"; in a terminal, `superci login aws --add`), for a control plane in one account and a place to move to in another; `superci planes create aws --region=… --account=ID` names the account. Each control plane is changed with the sign-in of its own account.
- A workspace is meant to have one control plane in use. If one has several that each serve a code host, its pages open on the list of them and carry the one shown in their address, and commands name theirs with `--plane=ID` (or `SUPERCI_PLANE=ID`); one that names none stops and lists them.

## 0.13.2 — 2026-10-12

Jobs wait for room under your AWS CPU limit instead of failing

- A job that AWS refuses because your account's limit of running CPUs is in use by your own jobs now waits for one of them to end, as it would on GitHub's own runners, and starts at the next sweep after. Before, it was tried three times in forty seconds and then failed. When nothing of yours runs there (the limit is below what the job asks, or something else in the account uses it), it still fails after three tries, and now says so plainly: how many CPUs it asked for, and the two limits to raise in Service Quotas, with their links.
- The runner that fails a job on GitHub with the reason is asked for as a spot machine and then as an on-demand one, in each of your regions (before: spot only, in the first region). So the reason is delivered even when the spot limit is the reason. Not when on-demand is turned off in your order.
- Jobs GitHub never told your control plane of are also looked for in repositories whose last job was up to two weeks ago, five of them at each look (before: only repositories with a job in the last day). The first push after a quiet weekend no longer rests on one event.
- Connecting an organization you do not own: the dialog offers a note to copy and send to an owner (GitHub lets only owners create an organization's App, and shows anyone else a 404). `superci github create OWNER --dry-run` prints the same note.
- Control planes of two teams reached from one computer (two cloud accounts signed in to, one after the other or side by side) can no longer damage each other. `superci leave` deletes the control plane it lets go of and the ones that serve nothing, and leaves one that serves a code host of its own (before: every control plane it found). A move refuses a target that serves a code host of its own (before: that one's GitHub App and settings were replaced). Delete refuses such a one as well. And a setting, an update or a delete is refused when SuperCI is signed in to another account than the control plane's own, saying which (before: it was written into the other account, or nowhere, and reported as done).
- `--plane=ID` is a check: a command stops, with nothing done, when the control plane it would act on is another one. `SUPERCI_PLANE` given without `SUPERCI_KEY` does the same, by id or by address. Before, the flag was accepted and ignored, and the variable alone too.
- `superci planes update ID` no longer makes the control plane it updated the one later commands act on.
- `superci leave --plane=ID --confirm` stops one control plane by itself: GitHub and GitLab stop sending it jobs and it is deleted, and the others go on as before. Whatever a `leave` or a delete leaves behind is named, with the command that removes it later.
- A setting that the control plane has not shown twenty seconds after it was written is said as that (before: reported as done).
- Each control plane is asked with a key of its own, made from the key kept on your computer and the control plane's address. Before, one key value sat in every control plane your sign-ins reached, so whoever could read one control plane's settings held a key the others took. A key from before goes on working until every control plane listed has been handed its own, then it is removed from them. `superci logout` now removes this computer's key from every control plane that has it (before: from one).
- A sign-in made by another SuperCI process on the same computer (a `superci login` in a terminal while the dashboard runs, a second dashboard) is taken in by a running dashboard at its next page. Before, the dashboard's next write put its own older state back and undid that sign-in. `superci logout` elsewhere signs a running dashboard out too.
- Cloudflare runners for a control plane that lives elsewhere go into the one Cloudflare account your sign-in reaches, or the one named (`superci runners create cloudflare --account=ID`); with several and none named, SuperCI asks which (before: the first one). The Control plane page says a control plane is signed in to only when the sign-in is for its own account.
- A second dashboard on the same computer works. With port 8976 taken, `superci dashboard` and `superci login aws` use the next free port and say so (before: "port 8976 is in use"). Signing in with AWS, Modal or GitHub comes back to that port (before, AWS's always came back to 8976, into the other dashboard). Each dashboard keeps its own tab signed in (before, opening one signed the other's tab out). Only Cloudflare's browser sign-in still needs port 8976 itself, and says so.

## 0.13.1 — 2026-10-12

A Settings page

- A Settings page, below Control plane in the sidebar: the name, the labels and the limits (largest machine, longest job, public repositories) moved there from Workflows, and so did signing out, which was under More. Workflows keeps the default machine and how to use your label.

## 0.13.0 — 2026-10-12

Many jobs at once leave no machine idle, and control planes sweep every minute

- Many jobs queued at once no longer leave a machine idling and a job called failed that passed. GitHub gives a waiting job to any idle runner with its label, so jobs often run on each other's machines; with three or more passing theirs around, the control plane could start one machine too many, let it idle for ten minutes, and then say "Its machine never started the job" of a job that had run elsewhere (seen with 16 jobs at once). No such machine is started now; a machine that ended with another job's work keeps its cost in the list; and a machine nobody waits for is ended at the first sweep after it had time to come up (a minute and a half on AWS), not after eight to ten minutes. Before ending one, the control plane asks GitHub whether its runner is busy, and a job that still waits with no machine coming gets that one.
- A burst of launches that AWS refuses for their rate ("RequestLimitExceeded", seen from the eighth job of a burst on) is asked again within the same seconds. Before, those jobs waited for the next sweep, up to two minutes.
- A control plane in AWS sweeps every minute (before: every two). `superci planes update` changes the schedule.
- A job that ran on an on-demand machine because spot was refused says so, in its row and in `superci jobs list`: "On-demand: your AWS spot limit in N. Virginia was reached". When that happened in the last day, a line above the jobs says how many, with the link to ask AWS for more. Before, only "on-demand" beside the machine showed it, at about twice the price.
- `superci login aws` opens on a page of SuperCI's with one button to AWS. When AWS answers “400 Bad Request” (an old AWS sign-in in the browser is in the way), Back comes to that page again, which then offers to sign out of AWS and try again.

## 0.12.0 — 2026-10-09

Your own labels and your own name

- Labels of your own. Your control plane answers to a list of labels, `superci` alone to begin with: add one on Workflows → Labels, or with `superci labels create acmeci`, and workflows can name it in `runs-on` (`runs-on: acmeci`, `acmeci/cpu=8/arch=arm64`). Every label in the list works at once, so workflows change one at a time and nothing waits the day you add one; remove a label when nothing names it any more. The one added last is the one shown in examples. Two to twenty-four lowercase letters and digits.
- A name of your own. Workflows → Name, or `superci name update AcmeCI`: the dashboard's header and tab say it, a GitHub App made for a further organization starts with it (AcmeCI acme …), GitLab's runners are described with it, and a job that could not be run says "AcmeCI could not run this job". `SuperCI` puts it back. The command stays `superci`.
- A move to another control plane takes the labels and the name along.
- Installs without Node too, as the same program: `brew install supercorp-ai/tap/superci`, `curl -fsSL https://superci.dev/install.sh | sh` (macOS and Linux; checked against npm's checksum, put in `~/.local/bin`), or `cargo install superci`. Then `superci dashboard`.

## 0.11.2 — 2026-10-09

Jobs GitHub never told SuperCI of get their machines

- A job that GitHub never told your control plane of now gets its machine all the same. GitHub sends each event once, and can lose one (seen: a job queued four seconds after a move changed the App's address was never sent anywhere, so it waited until cancelled). The control plane now asks GitHub which jobs wait for its runners: every five minutes for the repositories that had a job in the last day, and every sweep in the quarter of an hour after a move.
- After `superci planes move`, commands read the control plane moved to at once (before: the one moved away from, until `superci planes list` or the dashboard had looked again).
- `superci github_deliveries list` and `retrieve ID` show what GitHub says of the events it sent your control plane: when, what, how each was answered, and for one, which job, which address and what was answered. For a job that never got a machine.

## 0.11.1 — 2026-10-08

A new control plane no longer replaces the one in use

- `superci planes create`, with a control plane in use already: the new one no longer takes its place in what SuperCI keeps on your computer. In 0.11.0, commands run afterwards went to the new, empty control plane until the dashboard was opened again.
- After AWS has ended a sign-in that was SuperCI's only one, the dashboard and the commands that look go on working at the next start too (in 0.11.0 only until the program ended), and a change says that the sign-in has ended and to run `superci login aws`.
- A move to another control plane waits until the new one says every runner provider it was given is there, before GitHub and GitLab are switched over. Before, a job that arrived in the first minute could fail saying a provider was not added (seen with Cloudflare's containers).
- A command that would delete something and was not given `--confirm` says only that, without its resource's help after it.
- `superci login` says what it is waiting for and that it is done, without a line for each request of the browser.

## 0.11.0 — 2026-10-08

SuperCI stays signed in, and everything the dashboard does is a command

- SuperCI stays signed in. Its sign-ins to your clouds are kept in its own folder on your computer (`~/.superci`, readable by you alone), so the dashboard opens where you left it. An AWS sign-in still ends after twelve hours at most, as AWS has it; Cloudflare's no longer ends after an hour.
- Everything the dashboard does is also a command, for scripts and coding agents, in the shape of Stripe's CLI: `superci <resource> <operation> [id] [--param=value]`, with `list`, `retrieve`, `create`, `update` and `delete` wherever they fit. The resources: `jobs`, `planes` (also `move` and `allow`), `runners` (also `order`), `machine`, `limits`, `public_repos`, `github`, `gitlab`, `gitlab_projects` and `keys`; beside them `superci status`, `login`, `logout`, `dashboard` and `leave`. A command runs the same code as its page. `--json` prints one object; `--dry-run` checks a change and says what it would do; nothing is ever asked in the terminal; what would delete something needs `--confirm`; when a person is needed first (a sign-in), the answer names the command for it and the status is 3.
- The dashboard opens with `superci dashboard` (`npx @superci/cli dashboard`). `superci` alone lists the commands, and `superci help RESOURCE` (or `superci RESOURCE --help`) says more about one.
- `superci login [aws|cloudflare|modal]` signs in, in the browser, and ends; `superci logout` removes the sign-ins from this computer, asks Cloudflare to end its one, and has the control plane forget this computer's key. The dashboard's sidebar has the same under More → Sign out.
- After an AWS sign-in has ended, the dashboard still opens on your control plane and shows its jobs and settings (read with this computer's key), with a line saying the sign-in ended and a button to sign in again. Before, it would have shown the first screen as if nothing were known.
- SuperCI reads no other tool's credentials. `CLOUDFLARE_API_TOKEN`, `MODAL_TOKEN_ID` and `MODAL_TOKEN_SECRET` are no longer picked up; on a machine with no browser a sign-in is given by name: `SUPERCI_CLOUDFLARE_TOKEN`, `SUPERCI_MODAL_TOKEN_ID`, `SUPERCI_MODAL_TOKEN_SECRET`.
- The key the dashboard reads a control plane with lasts thirty days and is reused between runs (before: a new one, twelve hours, at every start).
- Keys that only read, for a coding agent or a script that should look and not change: `superci keys create agent` shows one once; with `SUPERCI_PLANE` and `SUPERCI_KEY` set, whatever looks (`superci status`, `superci jobs list`, `superci jobs retrieve ID`…) works with no sign-in on that machine, and nothing can be changed. Your control plane keeps only the key's SHA-256; a key ends by itself (30 days unless said otherwise) or with `superci keys delete`.
- `superci jobs retrieve ID` shows one job with the end of its log: GitHub's, read by your control plane with your App's token, or GitLab's. So why a job failed can be read without opening the code host.
- A change is seen at once on a control plane in AWS (before: up to fifteen seconds later, while it went on with the settings it had read). The dashboard and commands no longer wait there after each change, and a change made right after another starts from it.
- A job may run for six hours, as on GitHub's own runners (before: 70 minutes). Limits has a new setting, Longest job (`superci limits update --max-hours=N`), for another length: up to five days on AWS (the longest GitHub lets a job run on a runner of your own), a day on Modal; Cloudflare keeps a container six hours at most. A job's machine is ended at that limit, also when the control plane is gone.
- A release becomes what `npx @superci/cli` gives only once every one of its files downloads from npm, the launcher's too (npm lists a version minutes before it serves its file; for those minutes a new install failed).
- The dashboard has a new mark: four petals, as on superci.dev, in place of the two arrows.

## 0.10.7 — 2026-10-06

Runs on Windows

- `npx @superci/cli` works on Windows (x64, and arm64 through Windows' own x64 support). A release tries the package on both before it is published.
- Every push and pull request to the repository is built and tested on GitHub.

## 0.10.6 — 2026-10-06

Released from its repository on GitHub

- SuperCI is released by its repository on GitHub: one workflow builds the program for macOS and Linux (Apple silicon, Intel, arm64, x64), runs the tests, tries it through `npx`, and publishes `@superci/cli` to npm, which trusts that workflow (trusted publishing). No person's npm login or token is part of a release.
- Nothing changes in the program or in a control plane.

## 0.10.5 — 2026-10-06

Docker works in jobs on AWS

- Docker works in jobs on AWS: service containers, container jobs and `docker` steps. The machine image left Docker to root, so these failed; the runner's user is now let in before the runner starts, and Docker starts beside it.
- A GPU job in an AWS account that is allowed no GPU machines fails at once saying which allowance to raise, also when spot machines were refused for another reason (before: after three tries, with "AWS had no room").
- Both found in the first runs on real clouds.

## 0.10.4 — 2026-10-06

The dashboard reads the control plane again after the GitHub App is installed

- Back from creating and installing the GitHub App, the dashboard reads your control plane fresh and keeps looking until it says the App is installed (a control plane takes a few seconds to see what was just stored). Before, Overview could go on saying "Connect repositories" after GitHub was connected.
- A page shown from what the dashboard read a moment ago looks again once that has been read anew, so it does not stay on what was true before.

## 0.10.3 — 2026-10-06

Overview's set-up steps each lead to their own page

- Set up on Overview does nothing in place: each step says where it stands in a line and has one button to the page where it is done (Set up control plane, Connect repositories, Add runners, Open Workflows).
- Deploying a control plane has its own page, Setting up your control plane, with its steps; when it is done you are back on Overview. Overview says a deploy is running in one line, with a link there.
- The deploy's steps say what each one is (its permissions, its storage, its check for waiting jobs and leftover machines every 2 minutes on AWS).
- Runners: the AWS on-demand row says "one per job, never interrupted". Like every machine, an on-demand one is ended when its job ends.

## 0.10.2 — 2026-10-05

Overview shows its real shapes before there is a control plane

- Before there is a control plane, Overview is the page it will be: Set up with its first step open (one button, Set up control plane) and the steps after it in one row, then the day's figures and the latest jobs, still empty.
- An Overview with no jobs yet shows the same shapes at zero instead of one line.
- Dark mode is darker: near-black with neutral greys and white text, as on supercov.com.

## 0.10.1 — 2026-10-05

The order of your providers decides where a job goes without spot

- When AWS has no spot machine for a job, the order of your runner providers decides what happens: the job goes to the next provider in the list that can run it. AWS on-demand is a row of its own there (Runners), right under AWS until you move it, with its own limits (jobs at once, a monthly budget) and a switch to turn it off.
- The same when a provider cannot start a job's machine for any other reason (Cloudflare or Modal failing, AWS refusing the request, a provider refusing what the job asks, like GPUs): the job goes to the next provider that can run it instead of trying the same one again. When none can, each one's answer is said; the job is tried again twice, starting with the providers that have not failed it, then fails.
- With nothing below that can run the job (on-demand off, no other provider that fits), it waits for a spot machine instead of failing.
- A job run again after AWS took its spot machine back, and jobs started while spot is paused after several were taken, also go to the next provider below AWS's spot machines (before: always on-demand).

## 0.10.0 — 2026-10-04

The name is SuperCI

- The name is SuperCI. The program is `superci`, the label is `runs-on: superci` (with sizes: `superci/cpu=8`, `superci/gpu=any`, …), and what it makes in your clouds is named after it: control planes `superci-plane-<id>`, runner agents `superci-runners-<id>`, the GitHub App `SuperCI <owner>`, the tag `superci-plane`.

## 0.9.37 — 2026-10-04

Several GitLabs on one control plane

- Several GitLabs on one control plane: Repositories → Another GitLab adds another server, or another account's token on the same one, beside the first. Each is a row with its own settings (its projects, a new token, Disconnect) and its own line under Permissions; their jobs run on the same runners. Jobs and runners of different GitLabs are kept apart even when their numbers are the same.
- A GitLab connection's token can be replaced in its settings (New token) without disconnecting: the projects turned on stay on.
- A move takes every GitLab connection along.

## 0.9.36 — 2026-10-04

Permissions read at a glance, and GitHub and GitLab connect in three steps

- Control plane → Permissions reads at a glance: each row says in a few words how it stands, and when there is something to do, one Review button opens its steps (what is needed and why, then the one button or link that does it).
- "Change region" beside AWS is a button, like the others in its row.
- Connecting GitHub (the first organization or another) and GitLab are dialogs of three steps: where it is (the public one, or your own, which asks its address), whose jobs or which token, then the button that does it. Their rows have one button each.
- AWS's sign-in page answering "400 Bad Request" (it does when the browser holds an AWS console sign-in that has ended; AWS's own `aws login` has the same fault): back in the dashboard, a notice says the two ways on: sign in to the AWS console in another tab and try again, or "Sign out of AWS and try again", which clears the old sign-in and goes on to the sign-in.
- Signing in with AWS from a Review dialog comes back to that dialog, with everything to allow.
- Signed in to another AWS account than the one a control plane's role is in: Permissions says which is which.
- An AWS sign-in that has run out (they last twelve hours at most) is forgotten and asked for again, not shown as an error on every action.
- After an update, while its cloud still answers with the version before (Cloudflare can take a few minutes with containers), the dashboard says "Restarting" and looks again by itself, with no Update button meanwhile.

## 0.9.35 — 2026-10-04

Fixes from a second review

- Fixes found by a second review, of the three versions before:
  - A job whose runner was taken by another job gets a machine even if that other job's machine never comes up (before, it could stay queued).
  - Out of time while spot is refused: the job's next try goes straight to on-demand.
  - A job's end delivered twice by GitHub no longer ends the machine kept for the job that waits; a machine left idle by a cancelled job that takes another job is not ended under it.
  - A network of your own set or changed in the dashboard is used by the next job, not minutes later.
  - Two organizations of the same name on github.com and on a GitHub Enterprise Server are kept apart.
- Several jobs of one run taken back by AWS are run again together with that run's other failed jobs (GitHub takes one request for a run's new attempt).

## 0.9.34 — 2026-10-04

GitHub Enterprise

- GitHub Enterprise: an organization on your own GitHub Enterprise Server (3.10 or newer), or on GitHub Enterprise Cloud with data residency (yours.ghe.com), connects like one on github.com. When making its App, say where your GitHub is (Repositories → the field beside the name; empty: github.com). Its App, its jobs' runners and every link then use that server. One control plane can serve organizations on github.com and on your server at once.
- What it needs: the server can reach the control plane (it sends job events there), the control plane can reach the server's API, and runners can reach the server (on AWS, a network of your own does that for a server inside your network).
- A Cloudflare control plane hands its settings to its Durable Object in pieces, so many organizations' Apps fit.

## 0.9.33 — 2026-10-04

GitHub's full image on Cloudflare is checked piece by piece

- GitHub's full image on Cloudflare (experimental) is checked: every piece against its SHA-256 in the image's index; the index against the address, when the address ends in the index's checksum; the reader program against the index. A piece that is not what the index says is never used.
- An image that cannot be loaded fails the job at once saying why, and what was set up is taken down (before, the job ran in the small image, without the tools it expected).
- The reader survives what goes wrong: a piece that cannot be fetched fails only the reads of it, and is tried again when read again; its cache gives way when the job fills the disk (the oldest pieces are dropped, and fetched again if read again).
- `image-reader pack <image file> <directory>` makes what to upload: the pieces, their checksums, the hot list, the reader, in a directory named by the index's checksum. `crates/image-reader/try.sh` tries all of it for real in a local Linux container.
- The image's environment (/etc/environment) is read as names and values, never run.

## 0.9.32 — 2026-10-04

Your own network on AWS, and on-demand when no region has spot

- No room for a spot machine in any region: the job gets an on-demand one (the regions in order again) rather than waiting; its machine says "on-demand" in the job list.
- Spot machines taken back: Windows machines and GitLab jobs are handled too. A Windows machine ends the job's process so it fails at once; a GitLab job is run again by GitLab at once, on an on-demand machine. Several jobs of one GitHub run taken back are run again with one request.
- Your own network on AWS: Runners → AWS → Your own network takes a line a region (subnets, security groups, `private` for subnets without public addresses). Machines there start in your network, so jobs reach what it reaches and leave by its NAT. A network that is wrong is said, and no machine starts anywhere else. No new permission.
- Fixes found by a review of the last versions:
  - A job that passed just as AWS gave notice is not run again; a notice follows the machine to the job its runner took; re-runs survive GitHub not answering.
  - A failing runner that takes another job is said on that job, and that job's machine takes the first.
  - GitLab: a runner that takes another job's job no longer has its busy machine taken for one that never began; a job cancelled before a runner took it has its machine ended.
  - A machine that never began a job GitHub or GitLab no longer has waiting is ended, with none started again; a machine's age counts from its start, not from when its job arrived.
  - A network that cannot be read is an error (the job is tried again), never a reason to use AWS's default network.
  - Removing AWS deletes what lets the control plane start machines first, then its machines and network; a sign-in that ended is said before anything changes.
  - Adding an organization never replaces the first one's App on a guess; removing one forgets it even if GitHub will not uninstall its App; a move takes every App and waits for each.
  - `os=windows` and GPU labels no longer take a default machine's arm64 with them.

## 0.9.31 — 2026-10-04

Several GitHub organizations on one control plane

- Several GitHub organizations on one control plane: Repositories → Another organization makes a private App in that organization too (a private App belongs to one account), kept beside the first; its jobs run on the same runners, with the same limits. Each organization is a row (Install, Manage, Remove), and Control plane → Permissions says for each what its App asks for and what was accepted. Removing one uninstalls its App there; the App itself is deleted on GitHub.
- A move takes every organization's App along.

## 0.9.30 — 2026-10-04

GitHub's full runner image on Cloudflare (experimental)

- Cloudflare (experimental): jobs can run inside GitHub's full runner image, which a container's 20 GB disk cannot hold. Runners → Cloudflare → GitHub's full image takes the address the image is published at; the container shows it as one file and fetches only what a job reads (several pieces at once, the commonly used ones first), with a writable layer on its own disk. GitHub's runner starts inside it as on GitHub's machines (same tools, tool cache and environment). Empty: the small image, as before; if the image cannot be reached, the small image is used.
- New program `image-reader` (Linux): shows an image kept as small pieces at a public address as one local file.

## 0.9.29 — 2026-10-04

Spot machines taken back end their jobs cleanly

- AWS taking back a spot machine mid-job: the machine tells the control plane and stops its runner, so the job fails at once (GitHub otherwise waits many minutes for a runner it no longer hears from). Once the run has finished, that job is run again as a new attempt (with the jobs that need it), on an on-demand machine. GitHub's App needs Actions (write) for that: Control plane → Permissions says how; without it the job says it was not run again, and why.
- Two spot machines taken back within a quarter of an hour: jobs start on on-demand machines for half an hour.

## 0.9.28 — 2026-10-03

Spot machines try each zone of a region, cheapest first

- AWS spot machines try each zone of a region, cheapest first, also in the region's default network (before, AWS picked one zone, and a full zone meant the next region).
- A job AWS had no room for says what each region answered; "no GPU quota" only when every region refused for quota.

## 0.9.27 — 2026-10-03

A prompt for your coding agent to switch your workflows

- Workflows → Switch workflows: a prompt to paste into your coding agent (Claude, Codex, Copilot, Gemini) that moves a repository's jobs to SuperCI: every workflow, or one workflow first. Short prompts: what to change, what stays on GitHub (with why), one pull request (or GitLab merge request) with a table of the changes.

## 0.9.26 — 2026-10-03

Signing in with Modal comes back to the dashboard

- Signing in with Modal: Modal's page does not come back to the dashboard by itself, so while it waits every page looks again and notices the approval; Control plane → Permissions says to approve in Modal's tab and close it.

## 0.9.25 — 2026-10-03

A provider can be removed, with what SuperCI made for it

- Runners → a provider's settings → Remove: jobs stop going there at once, then what SuperCI made for it in that cloud is deleted with your sign-in there (AWS: its machines, their network and the control plane's role; Modal or Cloudflare: the runner agent). The control plane and your sign-ins stay; adding it back is Add provider. Not signed in there: sign in from the dialog, or remove it from SuperCI only (what stays is listed). Jobs running there are stopped, after saying so.
- A control plane in AWS can remove its AWS runners too (its own role keeps its control-plane policy) and add them back.
- Control plane → Permissions: Modal's runners work without a sign-in; it says so.

## 0.9.24 — 2026-10-03

The runner that fails a job is tried in each place

- The runner that fails a job on GitHub (see 0.9.15) is tried on each place in turn, and again each minute for half an hour while GitHub still has the job queued; before, a container that would not start left the job queued for a day.
- Overview: jobs from computers (from before they were set aside) are named so.

## 0.9.23 — 2026-10-03

A job whose machine never starts fails on GitHub, saying why

- A job whose machine would not start, three times, now fails on GitHub saying why, instead of staying queued there for a day.
- A cloud refusing what a job asks (Modal: GPUs need a payment method on the workspace) fails it at once with Modal's own words.
- AWS GPU jobs say which quota to raise even when a later region has no GPU image.

## 0.9.22 — 2026-10-03

GPUs and Windows on AWS

- GPUs: `runs-on: superci/gpu=any` gets one NVIDIA GPU (the least costly: T4), or name one: `superci/gpu=l4`, `gpu=a10g`, `gpu=l40s` on AWS or Modal, `gpu=a100`, `gpu=h100`, `gpu=h200`, `gpu=b200` on Modal. AWS uses RunsOn's image with NVIDIA's drivers; Modal's sandboxes get the GPU, priced per second.
- Windows: `runs-on: superci/os=windows` runs on AWS (Windows Server 2025, x64), spot by default, priced at Windows' rates.
- An AWS account that allows no GPU machines (AWS's quota for them starts at 0) fails GPU jobs at once, saying which quota to raise, instead of trying for a day.
- The machine picker (Workflows) offers Windows and GPUs.

## 0.9.21 — 2026-10-03

AWS machines in a network of their own, and one GitLab runner per job

- AWS machines start in a network of their own per control plane and region, with nothing let in: jobs can't reach each other or your other machines in AWS. The dashboard makes it when AWS is connected, when a region is added, with an update, or with Control plane → Permissions → Review; it is removed with the control plane. Until then, machines use the region's default network as before.
- AWS spot machines start in the region's cheapest zone for their type, then the next when it has no room.
- GitLab: each job gets a runner of its own, paused once it takes its job and removed after (runners were shared by jobs with the same tags). Runners from before are removed.

## 0.9.20 — 2026-10-03

Your own computers are set aside for now

- Your own computers are coming soon: until jobs on them can be kept apart from the computer as reliably as on a cloud, they can't be added. The computer agent (`superci join`) and its routes are gone; a macOS job fails at once, pointing to GitHub's macos-latest.

## 0.9.19 — 2026-10-02

macOS VM runners work in a folder of their own

- A macOS VM's runner works in a folder beside itself (macOS has no /home/runner).

## 0.9.18 — 2026-10-02

Your Mac runs macOS jobs in a VM per job

- Your Mac runs macOS jobs in a VM of its own per job (Tart, on Apple's virtualization; Cirrus Labs' plain macOS image), deleted after the job, so nothing a job does stays on the Mac. Two run at once at most. Jobs wait while the Mac fetches the image (once, about 27 GB).
- Running jobs on a computer itself (as you, with your files) is off unless turned on for that computer.
- A computer's jobs run in a folder without spaces in its path (GitHub's runner does not quote a step's script).

## 0.9.17 — 2026-10-02

macOS jobs mean Apple silicon

- `superci/os=macos` means Apple silicon (arm64), as GitHub's macos-latest does; `superci/arch=x64/os=macos` asks for an Intel Mac.
- A macOS job with no Mac added fails saying so, and how to add one (or to use GitHub's macos-latest).

## 0.9.16 — 2026-10-02

Workflows lists the public repositories the App is installed on

- Workflows → Limits lists the public repositories GitHub's App is installed on (jobs come only from those), each allowed with one click, instead of typing names.

## 0.9.15 — 2026-10-02

A job nothing can run fails at once, saying why

- A job nothing here can run (a machine no place has, like macOS with no Mac added; one larger than allowed; a place not added) fails at once on GitHub, saying why, instead of waiting a day: a small runner takes it and fails it before any step. A GitLab job like it is cancelled.
- A job waiting for a computer that went offline (the only place that can run it) fails after five minutes, the same way.

## 0.9.14 — 2026-10-02

Permissions: what each version asks of AWS, GitHub and GitLab

- Control plane → Permissions: for AWS, GitHub and GitLab, whether they allow what this version asks for, or what is missing, why, and how to give it. AWS's role is read while signed in to AWS and given what it lacks with Review → Allow; not signed in, what AWS refused lately is shown. GitHub: the App's and each installation's permissions, with links to give them. GitLab: the token's scopes.
- An update lists the permissions it also asks for (sidebar and Changelog), and gives AWS's what it lacks when signed in to AWS.
- AWS's permissions are made from one list in the code, each with what it allows, why and since when; the CloudFormation template (no longer used) is gone.

## 0.9.13 — 2026-10-02

Each provider shows this month as its cloud bills it

- Each provider on Runners shows this month as its cloud bills it: Cloudflare's containers after the usage Workers Paid includes, Modal's apps after the plan's credits (from Modal's own billing), AWS at the prices it billed.
- An AWS machine's cost includes what it sent (CloudWatch's count, at AWS's price for data sent out), added a few minutes after it ends.
- A Modal control plane no longer keeps a container up around the clock: its sweep's container goes as soon as it is done (it cost about $5 a month idle).

## 0.9.12 — 2026-10-02

Costs settled at the prices each cloud billed

- Costs are settled when a job ends. AWS: at the prices AWS billed for its time — its zone's spot price for each hour (or the on-demand list price), its disk at the region's gp3 price, and its public address ($0.005/h) — a minute at least. Cloudflare: as Cloudflare metered its container, read by the dashboard while signed in to Cloudflare. Until then a cost is marked as estimated (≈).
- Modal sandboxes are sized in CPUs as GitHub counts them (two to one of Modal's cores) and held to what they ask for, so each is billed exactly its size.
- The comparison with GitHub uses GitHub's arm64 prices for arm64 jobs; job costs show to the hundredth of a cent.

## 0.9.11 — 2026-10-02

Limits for public repositories, machine sizes and monthly spend

- Jobs from public repositories are refused unless the repository is allowed (Workflows → Limits); runs from a fork's pull request and `pull_request_target` runs are refused even then.
- A label asking for a machine larger than allowed (32 CPUs unless set otherwise in Workflows → Limits) is refused; every cloud runs at most 20 jobs at once unless set otherwise.
- Monthly budgets count on-demand AWS machines (estimated from their size) and the time a runner waits for its job; a Cloudflare container's wait counts its memory and disk (CPU is billed as used).
- An AWS machine powers itself off at its time bound twice over (a timer and a scheduled shutdown), so a job ending the timer no longer keeps it up.
- A control plane that moved forwards only events signed by GitHub or GitLab; job history older than two months is removed.
- The dashboard answers only on this computer's own address and makes changes only from its own pages.

## 0.9.10 — 2026-10-02

Moves to AWS or Modal switch over at once

- Moving to an AWS or Modal control plane switches over without waiting for it to read its settings again (it reads them fresh for a move's steps); a move brings Cloudflare's Location along.

## 0.9.9 — 2026-10-02

Cloudflare settings take effect in seconds

- Changes saved for a Cloudflare control plane take effect in seconds (its Worker hands the Durable Object the settings as they are now; the Durable Object kept the ones it started with for up to half a minute).

## 0.9.8 — 2026-10-02

A runner that takes another job's turn leaves no job behind

- A runner that takes a job other than its own (GitHub gives a waiting job to any runner with the label) no longer leaves its own job waiting forever when the other job's machine had failed: the job it was started for gets a new machine.

## 0.9.7 — 2026-10-02

Cloudflare has a location

- Cloudflare has a Location in its settings: where its containers start (eastern North America by default, near GitHub and GitLab; another area; or Automatic, where Cloudflare chooses).
- Region and location lists mark the one closest to the code hosts you connected (GitHub, gitlab.com).

## 0.9.6 — 2026-10-01

AWS regions in a list, and saves that show they are saving

- A Cloudflare control plane takes a new dashboard session's key at once (its Worker reads the secrets fresh and vouches for the key; the Durable Object kept the secrets it started with for about 15 seconds).
- After a move or an update the page reads afresh, so the one in use shows at once; a move says where it went.
- AWS's regions are a list in its settings: drag to reorder, add one, remove one.
- Saving a dialog shows Saving… on its button until it is done; a control plane that does not answer for a moment (a Worker restarting after a setting changed) keeps its last view, so its runners do not seem to vanish.
- Reordering runner providers saves in place ("Saving the order…", then "Order saved"); the page does not reload.

## 0.9.5 — 2026-10-01

A faster dashboard and a faster AWS control plane

- A faster first look: the dashboard searches every cloud at once and hands each control plane its key at once; an AWS or Modal control plane takes a new dashboard key at once (it read its settings every 15 or 10 seconds before).
- An AWS control plane runs with 1024 MB (it had 256 MB, about a seventh of a CPU): it starts and answers several times faster. Update sets it on one set up before.
- No more flicker while a page waits: it is redrawn only when something changed.
- Overview has no control plane chip; Workflows' default machine is one card, and Choose a machine… picks another.

## 0.9.4 — 2026-10-01

A job's label says plainly what it needs

- A job whose label names a runner provider this control plane has not added says so plainly ("its label needs Cloudflare runners, which this control plane has not added").
- Workflows: the default machine first; then the steps for GitHub Actions or GitLab CI; another size from Make a label…, a dialog.
- States read as words with a capital ("Connected", "Ready"); the ⋯ menu no longer nudges its row.

## 0.9.3 — 2026-10-01

Moving between control planes is safe and runs in the background

- Moving is non-destructive and runs in the background, its steps in its row. Your runner providers come along (Cloudflare's containers, Modal's sandboxes, AWS), and so does job history; nothing is removed from the old control plane, so you can move back. Move here first says what comes along and what needs a sign-in.
- The switch is safe: the new control plane waits on standby until GitHub and GitLab are pointed at it, and the old one passes on any event that still reaches it.
- Delete a control plane that is not in use (its Worker, function or app and storage, and the runner agents made for it); Stop using SuperCI lets GitHub and GitLab go and deletes everything from your clouds.
- Control plane is one list: the one in use, others to move to, and each cloud without one with Set up (its progress in its row). Delete and Stop using SuperCI are in each one's menu (⋯).
- Overview: no "Needs a look" list (each job's row says what went wrong); GitHub's price behind a small mark; a quiet line when there are no jobs yet; pages no longer flash "Reading your control plane" when one is slow to answer.

## 0.9.2 — 2026-10-01

One control plane in use, others to move to

- One control plane is in use at a time. Another (in another cloud or account) is somewhere to move to: Move here brings your GitHub App and its installations, GitLab and its projects' webhooks, the order of your runner providers, the default machine and your computers; jobs running at the time finish where they are.
- Every control plane answers to the same label (`runs-on: superci`), so workflows do not change on a move. A cloud account holds one control plane.
- A job whose machine's start was cut off midway (the control plane stopped while a cloud answered) is placed again after two minutes, twice at most; before, it stayed queued until GitHub redelivered its event.
- Your computers follow a move by themselves. Runner providers tied to a control plane (AWS, Cloudflare, Modal) are added again on the new one; Runners says which.

## 0.9.1 — 2026-10-01

Jobs keep their names, and Overview is rethought

- Jobs keep their names and their workflow's (GitLab: their stage), so lists say "test · app · ci" rather than numbers.
- Overview, rethought: jobs in a table (name, runner in words, time, cost, how it ended); what needs a look grouped by what happened, in plain words; where jobs ran only when more than one provider ran them. The control plane is one quiet chip with its own icon.
- Cloudflare's errors are recorded by their message.

## 0.9.0 — 2026-10-01

AWS machines in several regions, in order

- AWS machines can go to several regions in order: when one has no spot capacity (or quota) left, the next. Adding AWS sets US East (N. Virginia), closest to GitHub with the most spot capacity, then Ohio and Oregon; change them in AWS's settings on Runners.
- Adding AWS says what your account may run there (its spot CPU quota, as jobs of 4 CPU) and links to AWS's page to ask for more when it is low. Regions show their full names.
- Workflows, in the sidebar: how jobs ask for your runners, for the code hosts you connected, with the default machine and the picker for another.
- The control plane and What's new are pages of their own (Settings before); Overview says which line is your control plane.

## 0.8.1 — 2026-10-01

Machines that fail to start are tried again

- A machine that fails to start (Cloudflare's "temporarily unavailable", a spot shortage) is tried again, twice, instead of failing the job; a start always gets a fresh container.
- Overview, after supercov's report: the control plane and your label on one quiet line; Jobs (how many got a machine, the median wait for one, what they cost against GitHub's runners, what needs a look, the latest); where jobs ran.
- Every page waits in the shape of its own cards, the loader inside the first.
- Overview's measures: jobs in the last day with a chart by hour (those that ran, those that did not), the median wait for a machine, and spend next to GitHub's price for the same jobs. Pages' headers no longer float.
- Repositories: a Use it card switching between GitHub Actions and GitLab CI, with the steps for each; GitLab's projects and connection are its own settings page (Settings on its row).
- GitLab projects say when GitLab paused or disabled their webhook, and when the last event from GitLab arrived; Turn on all.

## 0.8.0 — 2026-10-01

Docker services and containers on Cloudflare

- GitHub jobs with `services:` and `container:` (and `docker://` steps) run on Cloudflare: Docker starts when a job first uses it, and containers share the machine's network (Cloudflare has no bridge networks). Service names and `job.services.<name>.ports` work as on GitHub; two services on one port would collide.
- Runner pools are called runner providers (Add a provider).

## 0.7.0 — 2026-10-01

GitLab CI

- GitLab CI, next to GitHub: connect GitLab with a token (made on GitLab in one click, with the scopes ticked), then turn projects on. Jobs whose `tags:` name your label (`tags: [superci/cpu=8]`) run on your runners; GitLab's own runners keep the rest.
- GitLab jobs run in Docker, as on GitLab's own runners: on AWS spot machines, Cloudflare containers (services on `localhost`) and your computers (macOS jobs on the Mac itself). Modal's sandboxes have no Docker, so they skip GitLab jobs and say why.
- One project runner per set of tags is made once and reused (GitLab has no runner for one job); each machine takes one job and ends.
- Repositories, in the sidebar: where jobs come from, GitHub and GitLab in one list (GitLab's connect form opens in its row, its projects below), and how a workflow asks for your runners on both. Overview's second step offers either.

## 0.6.0 — 2026-10-01

Modal as a control plane

- Modal as a control plane: a web endpoint in your Modal workspace, its state and settings in Modal Dicts, a sweep every minute. Sign in with Modal on the connect screen and deploy (about a minute).
- A Modal control plane starts Modal sandboxes for jobs itself (Add runners → Modal → Add), sized per job.
- `/health` also says the control plane's runs-on label.

## 0.5.2 — 2026-10-01

Cloudflare containers run until their job ends

- Cloudflare containers run until their job ends: under per-container scheduling Cloudflare stopped a container soon after its Durable Object went idle, which would have cut longer jobs short.
- Spend counts only what machines were paid for: a container from when its job began (one that never began cost nothing), an AWS machine from its launch.
- GitHub's price for the same jobs follows each job's size (2-core $0.006 a minute, 4-core $0.012, and so on) and shows as a small line under what was spent.

## 0.5.1 — 2026-10-01

A machine that never begins its job is tried again

- A machine that never begins its job (a container that does not start, a spot machine that does not boot) is tried again, twice, then the job fails saying why, instead of staying queued.
- A Cloudflare container that cannot start says so as the job's error.

## 0.5.0 — 2026-10-01

Cloudflare containers sized per job

- Cloudflare containers are sized per job (Cloudflare's per-container scheduling): 1 to 4 CPU, up to 12 GB and 20 GB disk. The standard is the largest, 4 CPU and 12 GB, since Cloudflare bills CPU only while it is used.
- Memory a label leaves out is each pool's usual amount: 4 GB per CPU, up to what the pool has (12 GB on Cloudflare). The machine picker shows what each pool gives.
- Cloudflare containers start in eastern North America, near GitHub, and run 20 jobs at once unless a pool's settings say otherwise.
- Updating a control plane waits while jobs run on Cloudflare (the update gives its containers a new setup).

## 0.4.0 — 2026-10-01

The default machine has its own line and dialog

- The default machine has its own line and dialog: what plain `runs-on: superci` gets, and any part a label leaves out.
- The machine picker starts at Default for everything and names only what you pick, so `superci/cpu=4` always means 4 CPU, whatever the default.
- A label that asks for CPU but not memory gets 4 GB per CPU, not the default machine's memory.

## 0.3.0 — 2026-10-01

Runner pools and a machine picker

- Runner pools: each cloud, and each of your computers, is a pool of its own. Drag pools to reorder them; each has its settings (jobs at once, a monthly budget; a computer is removed there).
- Machines: pick CPU, memory, disk, architecture and system to get the `runs-on` label, and see which pools can run it. Use as default sets what plain `runs-on: superci` gets.
- Rules by repository are gone from the page: a workflow picks a pool in its label instead (`runs-on: superci/provider=aws`).

## 0.2.0 — 2026-10-01

Machine sizes in the label, and your own computers

- Machine sizes in the label, in any order: `runs-on: superci/cpu=8`, `ram=32`, `disk=100`, `arch=arm64`, `os=macos`, `spot=false`, or a provider (`provider=aws`, `cloudflare`, `modal`).
- A default machine for `runs-on: superci`, set on the Runners page.
- Places in order, each with jobs at once and dollars a month. When every place is full, jobs wait for one.
- Your own computers: run `superci join` with a link from the dashboard. Linux jobs run in Docker, macOS jobs on the Mac.
- A computer that goes offline: jobs it had not begun move to the next place.
- The dashboard says when your control plane needs an update, and updates it.

## 0.1.0 — 2026-09-29

SuperCI's first release

- A control plane in your own Cloudflare or AWS account, set up from the dashboard.
- Runners in Cloudflare containers, AWS spot machines and Modal sandboxes.
- A GitHub App made and installed from the dashboard.
