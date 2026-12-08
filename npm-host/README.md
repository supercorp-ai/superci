# @superci/host

`superci-host`, SuperCI's program for your own computer: it runs your CI's jobs, each in a clean VM of its own that ends with it (Linux with KVM, or a Mac with Apple silicon).

```sh
npx @superci/host serve --plane=https://…
```

The command is on your dashboard: Providers → Your own computers. It shows a code to approve there, then takes jobs. `npx @superci/host service create` keeps it running when the computer starts.

The first time, it gets the program for this computer from SuperCI's release, checked by its signature, into `~/.superci/bin`; from then on the program moves to its control plane's version by itself. On a Mac, SuperCI for Mac (the menu bar app) does the same with a menu: `curl -fsSL https://superci.dev/install-host.sh | sh`.

https://superci.dev
