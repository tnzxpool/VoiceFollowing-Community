# VoiceFollowing for Ubuntu Desktop 24.04 (64-bit Intel/AMD)

[Download the installer](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc4/VoiceFollowing-1.1.0-RC4-Linux-amd64.deb). Open it with **App Center**, choose **Install** and authenticate if asked. If double-click opens an archive viewer, use **Open with → App Center**. The installer uses the Ubuntu repositories for FFmpeg and other required components. An internet connection may be needed.

Open **VoiceFollowing** in Applications. Studio opens in your browser. Select the icon again to return to a running session. To quit, choose **File → Exit** in Studio. Where supported, right-click the app icon and choose **Manual and demo** to find the guide and the optional eight-second practice file.

Each user gets a separate, writable copy of Studio on first launch (about 246 MB plus your recordings and downloaded models). The default folder is `~/.local/share/voicefollowing/rc4` under the user's XDG data directory. Removing the system package leaves this folder intact. It contains personal songs and settings. Keep a backup. To migrate from the portable build, export your song archive there and import it in the new app.

## Packaging and testing

From the repository root on Ubuntu 24.04 with desktop-file-utils and dpkg-dev installed, run `bash live-port/linux-deb/build.sh output`. You may pass a second argument pointing to the RC4 Linux tarball. Its SHA-256 is checked in both cases. The package uses the original RC4 engine and adds the launcher, desktop entry and icon. A new release must have its own payload hash and a migration plan for existing profiles.

The CI workflow installs the .deb on an isolated runner, invokes the desktop entry, checks local playback capabilities, reopens and quits the same session, then verifies persistence through another start. It uses a test browser handler, not a physical desktop.
