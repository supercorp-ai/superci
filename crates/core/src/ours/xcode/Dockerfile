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
RUN xcodebuild -downloadComponent MetalToolchain
RUN xcodebuild -downloadPlatform iOS

# As GitHub's Macs have them.
RUN brew install xcodegen swiftlint
