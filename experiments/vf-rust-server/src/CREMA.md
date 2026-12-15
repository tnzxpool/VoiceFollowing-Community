# CREMA chord recognition

Voice Following uses the local model [thebluescreen/crema-chords-onnx](https://huggingface.co/thebluescreen/crema-chords-onnx/tree/302ae89e3ed7753fc8da9cb08274aff446d8fe47). Pin crema_chords.onnx at that revision. SHA-256 is 3222e641f23f668caabb48498d8d4db258216753af8d1da2753da002eb786c1e. Preserve the accompanying LICENSE and NOTICE.md.

The original model, label order and transition probabilities come from [McFee and Bello, CREMA](https://github.com/bmcfee/crema/tree/051c91697fd16856a0a1019cc06ee1f11fb52c5f). This build bundles the model locally. The upstream notice describes the converter's application.

Build vf-crema.cpp from a Visual Studio x64 developer prompt with the ONNX Runtime 1.20.1 C and C++ session headers on the include path.

    cl /std:c++17 /EHsc /O2 /MT vf-crema.cpp

Put vf-crema.exe, crema_chords.onnx, onnxruntime.dll (CPU x64 1.27.0), LICENSE, NOTICE.md, ORT-LICENSE and ORT-ThirdPartyNotices.txt under Programma/StemBatch/.tools/crema. Run the worker from that directory. Standard input accepts 44100 Hz signed little-endian 16-bit mono PCM. Standard output is a JSON event array with source times in seconds. The helper limits audio to 30 minutes. It loads the PCM in RAM, processes overlapping windows and decodes the path across the full song. It runs outside LIVE. The Windows preview uses VF2. Updating the model or decoding parameters requires changing ENGINE in chord_analysis.rs to invalidate cached automatic maps.

Recheck with a short recording of C, Am, F, G, silence, and recorded music. Test adding plain lyrics after an instrumental chart, retaining edited chords, onsets after a save, and wrapping at a narrow viewport. The GuitarSet comparison uses ten comp microphone takes, the last chord annotation per JAMS file, weighting by annotated duration and excluding N. Root and quality are compared separately, ignoring inversions. This is a development sample, not a population estimate.
