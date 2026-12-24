# macOS MACOS with what images are made with: `superci/macos-MACOS-base`. (scratch: macOS as Apple installs it, with its
# Command Line Tools and GitHub's runner, as `os=macos` jobs without an image have it.)
FROM scratch

# Homebrew, as GitHub's Macs have it: its list of packages stays as it is this day, so a line that installs one gives
# the same whenever it runs on this Mac.
RUN curl -fsSL --retry 5 https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh | NONINTERACTIVE=1 bash
ENV HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1
ENV PATH=/opt/homebrew/bin:/opt/homebrew/sbin:$PATH
RUN brew config
