# VoiceFollowing

**1.1.0 RC4 · 1 January 2027** · [Download](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/tag/v1.1.0-rc4)

**English** · [Italiano](README.it.md)

**Turn your setlist into backing tracks.** Mute the part you want to play and save a separate mix for each song. On stage, read the lyrics and chords alongside your setlist and mixer. If you sing without a backing track, VoiceFollowing can follow your voice and scroll the lyrics as you sing.

By **Nizix · HTNZ Lab**. Free and open source for Windows, macOS and Linux. No registration required. No time limits.

**The interface and quick guide are available in 30 languages**, counting Simplified and Traditional Chinese separately. **Follow voice** currently supports singing in English and Italian.

[Download VoiceFollowing](https://htnzlab.it/prodotti/voicefollowing/index.html#download) · [Quick guide](prototypes/vf-portable/Manuale.html) · [Report an issue](https://github.com/tnzxpool/VoiceFollowing-Releases/issues/new) · [Support development](https://htnzlab.it/voicefollowing/contributo)

![VoiceFollowing in LIVE mode with chords below the lyrics, the setlist and a six-channel mixer with the bass muted](docs/voicefollowing-live.png)

*LIVE demo in Italian with sample data. The bass is muted so you can play it yourself.*

## New in RC4

- In **Songs**, select an instrument and compare takes at the same point on the waveform. Listening to what remains in **Other** is a temporary preview.
- In the tempo panel, **A** follows detected beats with a click. **B** prepares the backing track and individual stems at a fixed BPM. Check entrances, lyrics and chords before playing live.
- The compact **LIVE** setlist lets you select a song by title. Lyrics and chords have their own reading area.
- The 35 specialist profiles download on demand. **Complete** analysis requires an optional local classifier. Isolation quality depends on the recording.

**Upgrading** · Export your setlist first. Extract RC4 into a new folder, import the archive and check the mix before retiring your previous copy. Automatic lyrics lookup sends song metadata to LRCLIB. You can turn it off in the lyrics options.

## Get started

**RC4 test 1 · macOS 13.4 or later** — [Apple Silicon](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc4/VoiceFollowing-1.1.0-RC4-macOS-Silicon-test1.zip) · [Intel](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/download/v1.1.0-rc4/VoiceFollowing-1.1.0-RC4-macOS-Intel-test1.zip). Check About This Mac to choose the right build and open VoiceFollowing.app from Finder. [Test instructions and limitations](https://github.com/tnzxpool/VoiceFollowing-Releases/releases/tag/v1.1.0-rc4).

**Security** — Mac packages are locally signed and have not been notarized by Apple. Gatekeeper may block them. If macOS reports damage or malware, stop and leave security protections enabled.

[Changelog](CHANGELOG.md)

1. Extract the download into a new folder. Keep your previous folder if it contains songs.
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
