# VoiceFollowing

**1.1.0 RC4 · 1 January 2027** · [Release notes](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/tag/v1.1.0-rc4)

**English** · [Italiano](README.it.md)

Choose **one download**. Each package includes Studio and LIVE, ready to use.

- **[Download for Windows x64](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc4/VoiceFollowing-1.1.0-RC4-Windows-x64.zip)** · ZIP · 283 MB
- **[Download for Mac · Apple Silicon (M1, M2, …)](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc4/VoiceFollowing-1.1.0-RC4-macOS-Silicon-test1.zip)** · ZIP · Test 1 · 130 MB
- **[Download for Mac · Intel](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc4/VoiceFollowing-1.1.0-RC4-macOS-Intel-test1.zip)** · ZIP · Test 1 · 131 MB
- **[Download for Ubuntu 24.04 x86_64](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc4/VoiceFollowing-1.1.0-RC4-Linux-amd64.deb)** · DEB · 120 MB

**Windows** · Choose **Extract all** in a new folder you can write to. Double-click **VoiceFollowing.exe** and keep the **Programma** folder next to it. Windows may show a [SmartScreen warning](https://learn.microsoft.com/windows/apps/package-and-deploy/smartscreen-reputation) because the launcher is unsigned.

**Mac** · Requires macOS 13.4 or later. Check **Apple menu → About This Mac** for your chip. Unzip and double-click **VoiceFollowing.app** in Finder. These test builds are signed locally and have not been notarized by Apple. [Gatekeeper](https://support.apple.com/en-us/102445) may block them.

**Ubuntu 24.04** · Double-click the **.deb** file, select **Install** and open **VoiceFollowing** from Applications. If an archive viewer opens, choose **Open with → App Center**.

<details>
<summary>First launch, security warnings and the portable Linux archive</summary>

- Only open a download whose source you trust. Keep system protections enabled. Stop if your computer reports malware or a damaged file.
- **Windows** requires [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/). If it is already installed, you are set.
- **Mac** may ask to download the audio tools FFmpeg and ffprobe. The app opens in your browser and runs locally.
- **Ubuntu** also installs FFmpeg if needed. Click the icon again to return to Studio. Choose **File → Exit** to quit. [Launcher guide and source](https://github.com/tnzxpool/VoiceFollowing-Community/tree/f241e8c86846e42439f59a85aa146aa2135b6906/live-port/linux-deb) · [DEB SHA-256](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc4/VoiceFollowing-1.1.0-RC4-Linux-amd64.deb.sha256)
- **Portable alternative** · [Linux x86_64 archive](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc4/VoiceFollowing-1.1.0-RC4-Linux-x86_64.tar.gz). Install FFmpeg and ffprobe, extract the TAR.GZ and run `bash VoiceFollowing.command` in the extracted folder.

</details>

**Turn your setlist into backing tracks.** Mute the part you want to play and save a separate mix for each song. On stage, read the lyrics and chords alongside your setlist and mixer. If you sing without a backing track, VoiceFollowing can follow your voice and scroll the lyrics as you sing.

By **Nizix · HTNZ Lab**. Free and open source for Windows, macOS and Linux. No registration required. No time limits.

**The interface and quick guide are available in 30 languages**, counting Simplified and Traditional Chinese separately. **Follow voice** currently supports singing in English and Italian.

[Quick guide](prototypes/vf-portable/Manuale.html) · [Report an issue](https://github.com/tnzxpool/VoiceFollowing-Releases/issues/new) · [Support development](https://htnzlab.it/voicefollowing/contributo)

![VoiceFollowing in LIVE mode with chords below the lyrics, the setlist and a six-channel mixer with the bass muted](docs/voicefollowing-live.png)

*LIVE demo in Italian with sample data. The bass is muted so you can play it yourself.*

## New in RC4

- In **Songs**, select an instrument and compare takes at the same point on the waveform. Listening to what remains in **Other** is a temporary preview.
- In the tempo panel, **A** follows detected beats with a click. **B** prepares the backing track and individual stems at a fixed BPM. Check entrances, lyrics and chords before playing live.
- The compact **LIVE** setlist lets you select a song by title. Lyrics and chords have their own reading area.
- The 35 specialist profiles download on demand. **Complete** analysis requires an optional local classifier. Isolation quality depends on the recording.

**Upgrading** · Export your setlist first. Install the DEB or extract RC4 into a new folder, import the archive and check the mix before retiring your previous copy. Automatic lyrics lookup sends song metadata to LRCLIB. You can turn it off in the lyrics options.

## Get started

[Changelog](CHANGELOG.md)

1. Install the DEB on Ubuntu or extract the ZIP on Windows and Mac. Keep your previous folder if it contains songs.
2. In **Songs**, import a local audio file and choose which tracks to prepare. The app asks before downloading the models it needs.
3. Check the lyrics, chords and click track. Arrange your songs in **Setlists**, then open **LIVE**.
4. To sing without a backing track, turn off **Backing track**, check the vocal language and select **Follow voice**. Select **Pause** to stop listening.

The speech recognition models are included. How well the lyrics follow you depends on your voice, background noise and how closely you sing the words on screen. Rehearse with your own microphone and sound system before a show.

## Source and contributions

The public source history starts with RC3 revision 7. See [BUILD.md](BUILD.md) for build instructions. This repository excludes HTNZ Lab web services, user data, model weights and credentials.

When reporting a problem, include your operating system, the app version and steps to reproduce it. Keep personal information, music projects and recordings private. We welcome fixes, translations and reports from testing on real hardware.

## License and credits

The original application code is licensed under the [GNU General Public License version 3](LICENSE), with the attribution terms in [NOTICE.txt](NOTICE.txt). Professional use is permitted. If you distribute a modified version, retain the credits, identify your changes and provide the corresponding source as required by the license. Components with their own licenses retain their respective terms.

VoiceFollowing uses Vosk for speech recognition and [StemBatch](https://github.com/tnzxpool/StemBatch) and [rust-stem-separator](https://github.com/tnzxpool/rust-stem-separator) for audio processing. Thanks to the authors of the libraries, tools and models that make this possible. See [third-party notices](THIRD_PARTY_NOTICES.md).
