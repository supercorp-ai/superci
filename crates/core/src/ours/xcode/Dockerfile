# macOS with the Xcode that is installed on the Mac this is made on: `superci/xcode-27.3` and the like, and the newest
# all the Macs have as `superci/macos-26` and `superci/xcode-27`.
FROM superci/macos-MACOS-base

# From the Mac's own Applications. Nothing is asked of Apple for it.
COPY --from=mac Xcode_XCODE.app /Applications/Xcode_XCODE.app
# Its other names, as on GitHub's Macs (26.3 is 26.3.0 there too, and 26.4.1 is 26.4) and on GitLab's.
RUN <<EOF
app=Xcode_XCODE.app
v=${app#Xcode_}
v=${v%.app}
case $v in
  *_*) more= ;;
  *.*.*) more="_${v%.*} -$v" ;;
  *) more="_$v.0 -$v.0" ;;
esac
for n in "" $more; do sudo ln -sfn "/Applications/$app" "/Applications/Xcode$n.app"; done
EOF
RUN sudo xcode-select -s /Applications/Xcode_XCODE.app
RUN sudo xcodebuild -license accept
RUN sudo xcodebuild -runFirstLaunch
# (Apple's answer to these two fails now and then, and is right a moment later.)
RUN <<EOF
# Apple's Metal toolchain, 0.7 GB
for i in 1 2 3 4 5; do xcodebuild -downloadComponent MetalToolchain && exit 0; sleep $((i * 10)); done
exit 1
EOF
RUN <<EOF
# Apple's iOS simulator, about 8 GB
for i in 1 2 3 4 5; do xcodebuild -downloadPlatform iOS && exit 0; sleep $((i * 10)); done
exit 1
EOF

# GitHub's tools for its Macs, put in as GitHub does (github.com/actions/runner-images); the last two of the first list
# are not GitHub's. What is left out, and why: scripts/github-mac.py. A tool that cannot be had on some day is left out
# then, and the image is made without it.
ENV LC_ALL=en_US.UTF-8 LC_CTYPE=en_US.UTF-8 AGENT_TOOLSDIRECTORY=/Users/runner/hostedtoolcache RUNNER_TOOL_CACHE=/Users/runner/hostedtoolcache
ENV PIPX_BIN_DIR=/Users/runner/.local/bin PIPX_HOME=/Users/runner/.local/pipx ANDROID_HOME=/Users/runner/Library/Android/sdk ANDROID_SDK_ROOT=/Users/runner/Library/Android/sdk
ENV PATH=/opt/homebrew/opt/rustup/bin:/opt/homebrew/lib/ruby/gems/3.4.0/bin:/opt/homebrew/opt/ruby@3.4/bin:/Users/runner/.local/bin:$PATH:/Users/runner/.cargo/bin:/Users/runner/Library/Android/sdk/platform-tools:/Users/runner/Library/Android/sdk/cmdline-tools/latest/bin
RUN <<EOF
# Homebrew's: git, gh, cmake, Python, Node, Ruby and the like
all="git git-lfs jq curl wget gh gnupg gnu-tar p7zip zstd aria2 yq unxip openssl@3 openssl@4 libpq libsodium gmp perl pkgconf cmake ninja ant maven gradle bazelisk kotlin carthage swiftformat xcbeautify xcodes awscli ruby@3.4 node@24 python3 pipx rustup xcodegen swiftlint"
brew install $all || for t in $all; do brew install $t || echo "Left out: $t"; done
brew link --force --overwrite node@24
ln -sf "$(brew --prefix openssl@4)/bin/openssl" "$(brew --prefix)/bin/openssl"
git lfs install && sudo git lfs install --system
EOF
RUN npm install -g yarn || echo "Left out: yarn"
RUN for g in "activesupport -v 7.2.2.1" multi_json bundler cocoapods fastlane; do gem install --no-document $g || gem install --no-document $g || echo "Left out: $g"; done
RUN rustup set profile minimal && rustup default stable && rustup component add rustfmt clippy || echo "Left out: Rust"
RUN <<EOF
# Java 11, 17, 21 and 25 (Temurin)
for v in 11 17 21 25; do
  curl -fsSL --retry 5 "https://api.adoptium.net/v3/assets/latest/$v/hotspot?os=mac&architecture=aarch64&image_type=jdk" > /tmp/java.json || { echo "Left out: Java $v"; continue; }
  at=$RUNNER_TOOL_CACHE/Java_Temurin-Hotspot_jdk/$(jq -r '.[0].version.semver' /tmp/java.json | tr + - | sed 's/\.LTS//')
  mkdir -p "$at/arm64"
  curl -fsSL --retry 5 "$(jq -r '.[0].binary.package.link' /tmp/java.json)" | tar xz -C "$at/arm64" --strip-components=1 || { echo "Left out: Java $v"; rm -rf "$at"; continue; }
  touch "$at/arm64.complete"
  sudo ln -sfn "$at/arm64" "/Library/Java/JavaVirtualMachines/Temurin-Hotspot-$v.jdk"
done
EOF
ENV JAVA_HOME_11_arm64=/Library/Java/JavaVirtualMachines/Temurin-Hotspot-11.jdk/Contents/Home JAVA_HOME_17_arm64=/Library/Java/JavaVirtualMachines/Temurin-Hotspot-17.jdk/Contents/Home
ENV JAVA_HOME_21_arm64=/Library/Java/JavaVirtualMachines/Temurin-Hotspot-21.jdk/Contents/Home JAVA_HOME_25_arm64=/Library/Java/JavaVirtualMachines/Temurin-Hotspot-25.jdk/Contents/Home
ENV JAVA_HOME=/Library/Java/JavaVirtualMachines/Temurin-Hotspot-21.jdk/Contents/Home
RUN <<EOF
# PowerShell, with Pester and PSScriptAnalyzer
v=$(curl -fsSL --retry 5 https://raw.githubusercontent.com/PowerShell/PowerShell/master/tools/metadata.json | jq -r '.LTSReleaseTag[]' | sort -V | tail -1)
curl -fsSL --retry 5 -o /tmp/pwsh.pkg "https://github.com/PowerShell/PowerShell/releases/download/$v/powershell-${v#v}-osx-arm64.pkg" && sudo installer -pkg /tmp/pwsh.pkg -target / && sudo ln -sf /usr/local/bin/pwsh /usr/local/bin/powershell || echo "Left out: PowerShell"
rm -f /tmp/pwsh.pkg
sudo pwsh -command "Install-Module Pester, PSScriptAnalyzer -Force -Scope AllUsers" || echo "Left out: Pester and PSScriptAnalyzer"
for d in .local .cache .config .dotnet; do [ ! -e ~/$d ] || sudo chown -R runner ~/$d; done
EOF
RUN <<EOF
# Android's SDK, without its NDKs
mkdir -p $ANDROID_HOME/cmdline-tools
curl -fsSL --retry 5 -o /tmp/android.zip https://dl.google.com/android/repository/commandlinetools-mac-12266719_latest.zip && unzip -q /tmp/android.zip -d $ANDROID_HOME/cmdline-tools && mv $ANDROID_HOME/cmdline-tools/cmdline-tools $ANDROID_HOME/cmdline-tools/latest
rm -f /tmp/android.zip
yes | sdkmanager --licenses > /dev/null
yes | sdkmanager platform-tools "platforms;android-35" "platforms;android-36" "build-tools;35.0.0" "build-tools;36.0.0" > /dev/null || echo "Left out: Android's SDK"
EOF
