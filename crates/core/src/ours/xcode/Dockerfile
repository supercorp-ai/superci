# macOS with the Xcode that is installed on the Mac this is made on: `superci/xcode-27.3` and the like, and the newest
# all the Macs have as `superci/macos-26` and `superci/xcode-27`.
FROM superci/macos-MACOS-base

# From the Mac's own Applications. Nothing is asked of Apple for it.
COPY --from=mac Xcode_XCODE.app /Applications/Xcode_XCODE.app
RUN sudo ln -sfn /Applications/Xcode_XCODE.app /Applications/Xcode.app
RUN sudo xcode-select -s /Applications/Xcode_XCODE.app
RUN sudo xcodebuild -license accept
RUN sudo xcodebuild -runFirstLaunch
RUN xcodebuild -downloadComponent MetalToolchain
RUN xcodebuild -downloadPlatform iOS

# As GitHub's Macs have them.
RUN curl -fsSL --retry 5 https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh | NONINTERACTIVE=1 bash
ENV HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1
RUN brew install xcodegen swiftlint
