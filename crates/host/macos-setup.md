# Add tools to macOS jobs on your Mac

On a Mac that you joined to SuperCI, give the host a folder with a Bash script named `setup.sh` and any installers it needs.

```sh
superci-host serve --macos-setup="$HOME/superci-tools"
```

Use an absolute path to a dedicated folder outside SuperCI's storage. Put only regular files there. Use files you trust and keep secrets out. Every macOS job on this host can read anything the script installs.

SuperCI mounts a read-only copy in the setup VM after it installs the runner. It runs `/bin/bash -e ./setup.sh` as root in that folder, with no input. The standard setup and your script share a one-hour limit. Do not restart or shut down the VM. Jobs get the resulting image without the shared folder.

If macOS asks inside the setup VM, SuperCI allows Terminal to read network volumes so it can open the installer share. This permission can persist in job clones. It does not change permissions on the host Mac.

Restart the host after you change a file. SuperCI checks the file names and contents before it reuses an image. If setup fails, the host takes no macOS jobs until it can build the requested image. Omit the flag to use the standard image.

For example, to install Xcode and an iOS simulator, supply your own `Xcode.xip` and `iOS.dmg` from Apple. The example accepts Apple's license inside the VM. Use it only if you have reviewed the terms and have authority to accept them. To opt in, create an empty file named `accept-xcode-license` in the setup folder.

```bash
# setup.sh
set -euo pipefail
test -f accept-xcode-license || exit 1
files=$PWD
cd /Applications
xip --expand "$files/Xcode.xip"
xcode-select --switch /Applications/Xcode.app/Contents/Developer
xcodebuild -license accept
xcodebuild -runFirstLaunch
sudo -u runner -H xcrun simctl runtime add "$files/iOS.dmg"
sudo -u runner -H xcrun simctl list runtimes
```

Set `LANG` and `LC_ALL` to `en_US.UTF-8` in workflows that need UTF-8. Use `runs-on: superci/os=macos` and equip each eligible Mac with the same tools.
