//! StemBatch Rust command line entry point.

use std::io::{self, Write};
use std::path::Path;

fn run() -> Result<i32, String> {
    let args: Vec<_> = std::env::args_os().collect();
    if args.get(1).is_some_and(|mode|mode=="studio-pass"){
        if args.len()!=6{return Err("studio-pass <root> <job> <profilo> <campioni>".into())}
        let root=Path::new(&args[2]).canonicalize().map_err(|e|e.to_string())?;
        vf_core::studio_pass(&root,args[3].to_str().ok_or("Job non valido")?,
            args[4].to_str().ok_or("Profilo non valido")?,args[5].to_string_lossy().parse().map_err(|_|"Durata non valida")?)?;
        return Ok(0)
    }
    if args.get(1).is_some_and(|mode| mode == "model-catalog") {
        println!("{}",vf_core::model_catalog::catalog());
        return Ok(0);
    }
    if args.get(1).is_some_and(|mode| mode == "install-profile") {
        if args.len()!=5 || args[4]!="--consent" {return Err("install-profile <root> <id from model-catalog> --consent".into())}
        let id=args[3].to_str().ok_or("Profilo non valido")?;
        println!("{}",vf_core::model_catalog::install(Path::new(&args[2]),id,true)?);
        return Ok(0);
    }
    if args.get(1).is_some_and(|mode| mode == "model-readiness") {
        if args.len() != 3 { return Err("model-readiness richiede la root StemBatch".into()); }
        let root = Path::new(&args[2]).canonicalize().map_err(|error| error.to_string())?;
        if !root.is_dir() { return Err("La root del progetto non è una cartella".into()); }
        println!("{}", vf_core::model_profiles::all_profiles(&root));
        return Ok(0);
    }
    if args.len() < 4
        || (args[1] != "plan"
            && args[1] != "normalize"
            && args[1] != "reserve"
            && args[1] != "run"
            && args[1] != "run-mp3-direct"
            && args[1] != "titles"
            && args[1] != "list-file"
            && args[1] != "playlist"
            && args[1] != "local-mp3"
            && args[1] != "local-mp3-direct"
            && args[1] != "local-media-direct"
            && args[1] != "youtube-direct"
            && args[1] != "vf-export"
            && args[1] != "verify-stems")
    {
        return Err(concat!(
            "Uso: stembatch-rs <plan|normalize|reserve|run|run-mp3-direct|verify-stems> ",
            "<root> <request.json|song-folder> [--voicefollowing] [--legacy-wav]; ",
            "vf-export <root> <result.json|batches> <export-id>; ",
            "<titles|list-file|playlist> <root> <job-id> <input> ",
            "[--run|--run-mp3-direct] [--legacy-wav] [--voicefollowing] [--model scnet_int8|cpu5|cpu6|htdemucs_6s]; ",
            "local-mp3 <root> <job-id> <source.mp3> <artist> <title> ",
            "[--fetch-lyrics] [--legacy-wav] [--model scnet_int8|cpu5|cpu6|htdemucs_6s]; ",
            "local-media-direct <root> <job-id> <source.mp3|mp4|m4a|webm> <artist> <title> ",
            "--model scnet_int8|cpu5|cpu6 [--fetch-lyrics]; model-readiness <root>; ",
            "model-catalog; install-profile <root> <id from model-catalog> --consent; ",
            "youtube-direct <root> <job-id> <URL> <artist> <title> --model PROFILE [--fetch-lyrics]"
        ).into());
    }
    let root = Path::new(&args[2])
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !root.is_dir() {
        return Err("La root del progetto non è una cartella".into());
    }
    if args[1] == "titles" || args[1] == "list-file" || args[1] == "playlist" {
        if args.len() < 5 {
            return Err("Input diretto: servono job-id e testo, file o URL".into());
        }
        let job_id = args[3].to_str().ok_or("job-id non Unicode")?;
        let input = args[4].to_str().ok_or("input non Unicode")?;
        let mut mode = vf_core::submission::SubmitMode::default();
        let mut index = 5;
        while index < args.len() {
            let flag = args[index].to_str().ok_or("Opzione non Unicode")?;
            match flag {
                "--run" => {
                    if mode.mp3_direct { return Err("Scegliere una sola modalità di esecuzione".into()); }
                    mode.run = true;
                },
                "--run-mp3-direct" => {
                    if mode.run { return Err("Scegliere una sola modalità di esecuzione".into()); }
                    mode.run = true;
                    mode.mp3_direct = true;
                },
                "--legacy-wav" => mode.legacy_wav = true,
                "--voicefollowing" => mode.voicefollowing = true,
                "--skip-separation" => mode.skip_separation = true,
                "--batch-size" | "--chunk-seconds" | "--segment" | "--device" | "--model" => {
                    index += 1;
                    let value = args
                        .get(index)
                        .and_then(|part| part.to_str())
                        .ok_or("Valore opzione mancante")?;
                    match flag {
                        "--batch-size" => {
                            mode.batch_size = value.parse().map_err(|_| "batch-size non valido")?
                        }
                        "--chunk-seconds" => {
                            mode.chunk_seconds =
                                value.parse().map_err(|_| "chunk-seconds non valido")?
                        }
                        "--segment" => {
                            mode.segment = value.parse().map_err(|_| "segment non valido")?
                        }
                        "--model" => mode.model = vf_core::job::BaseModel::parse(value)?,
                        _ => mode.device = value.into(),
                    }
                }
                _ => return Err(format!("Opzione sconosciuta: {flag}")),
            }
            index += 1;
        }
        if mode.legacy_wav && mode.mp3_direct {
            return Err("--legacy-wav non puo' accompagnare --run-mp3-direct".into());
        }
        if !mode.legacy_wav && mode.skip_separation {
            return Err("--skip-separation richiede --legacy-wav".into());
        }
        if mode.legacy_wav && mode.model != vf_core::job::BaseModel::default() {
            return Err("Il profilo scelto richiede la modalità MP3".into());
        }
        let result = if args[1] == "titles" {
            vf_core::submission::submit_titles(
                &root,
                job_id,
                vf_core::submission::InputIdentity::Text(input),
                input,
                mode,
            )?
        } else if args[1] == "list-file" {
            vf_core::submission::submit_list_file(&root, job_id, Path::new(&args[4]), mode)?
        } else {
            vf_core::submission::submit_playlist(&root, job_id, input, mode)?
        };
        println!("{result}");
        return Ok(
            if result["status"] == "needs_review" || result["status"] == "partial" {
                2
            } else {
                0
            },
        );
    }
    if args[1] == "youtube-direct" {
        if args.len() < 9 {
            return Err("youtube-direct richiede root, job-id, URL, artista, titolo e --model.".into());
        }
        let arg = |index: usize| args.get(index).and_then(|part| part.to_str()).ok_or("Argomento non Unicode o mancante.");
        if arg(7)? != "--model" || args.len() > 10 || (args.len() == 10 && arg(9)? != "--fetch-lyrics") {
            return Err("Opzioni YouTube: --model PROFILO [--fetch-lyrics].".into());
        }
        let model = vf_core::job::BaseModel::parse(arg(8)?)?;
        let report = vf_core::runner::run_youtube_public(&root, arg(3)?, arg(4)?, arg(5)?, arg(6)?, model, args.len() == 10)?;
        println!("{report}");
        return Ok(0);
    }
    let local_media = args[1] == "local-media-direct";
    if local_media || args[1] == "local-mp3" || args[1] == "local-mp3-direct" {
        if args.len() < 7 {
            return Err("Importazione locale: servono job-id, file, artista e titolo".into());
        }
        let mut fetch_lyrics = false;
        let mut legacy_wav = false;
        let mut skip_separation = false;
        let mut model = None;
        let mut options = args[7..].iter();
        while let Some(flag) = options.next() {
            match flag.to_str() {
                Some("--skip-separation") => skip_separation = true,
                Some("--fetch-lyrics") => fetch_lyrics = true,
                Some("--legacy-wav") => legacy_wav = true,
                Some("--model") if model.is_none() => {
                    let name = options.next().and_then(|part| part.to_str())
                        .ok_or("Nome del modello mancante")?;
                    model = Some(vf_core::job::BaseModel::parse(name)?);
                }
                _ => {
                    return Err(format!(
                        "Opzione locale sconosciuta: {}",
                        flag.to_string_lossy()
                    ))
                }
            }
        }
        if (local_media || args[1] == "local-mp3-direct") && legacy_wav {
            return Err("L'importazione diretta non supporta --legacy-wav".into());
        }
        if skip_separation && !legacy_wav {
            return Err("--skip-separation richiede --legacy-wav".into());
        }
        let model = model.unwrap_or_default();
        if legacy_wav && model != vf_core::job::BaseModel::default() {
            return Err("Il profilo scelto richiede la modalità MP3".into());
        }
        let job_id = args[3].to_str().ok_or("job-id non Unicode")?.to_string();
        let source_mp3 = Path::new(&args[4]).to_path_buf();
        let artist = args[5].to_str().ok_or("artista non Unicode")?.to_string();
        let title = args[6].to_str().ok_or("titolo non Unicode")?.to_string();
        let result = if legacy_wav {
            let spec = vf_core::local_runner::LocalJob {
                job_id, source_mp3, artist, title, skip_separation, fetch_lyrics,
            };
            vf_core::local_runner::run_local_job(&spec, &root)?
        } else {
            let spec = vf_core::local_mp3_direct::DirectLocalJob {
                job_id, source_mp3, artist, title, fetch_lyrics, model,
            };
            if local_media {
                vf_core::local_mp3_direct::run_media(&spec, &root)?
            } else {
                vf_core::local_mp3_direct::run(&spec, &root)?
            }
        };
        println!("{result}");
        return Ok(0);
    }
    if args[1] == "vf-export" {
        if args.len() != 5 {
            return Err("vf-export richiede root, sorgente e export-id".into());
        }
        let export_id = args[4].to_str().ok_or("export-id non Unicode")?;
        let result = vf_core::vf_export::export(&root, Path::new(&args[3]), export_id)?;
        println!("{result}");
        return Ok(0);
    }
    let is_run = args[1] == "run" || args[1] == "run-mp3-direct";
    let mut export_after_run = false;
    let mut legacy_wav = false;
    if is_run {
        for flag in &args[4..] {
            match flag.to_str() {
                Some("--voicefollowing") => export_after_run = true,
                Some("--legacy-wav") if args[1] == "run" => legacy_wav = true,
                _ => return Err(format!("Opzione non valida: {}", flag.to_string_lossy())),
            }
        }
    } else if args[1] == "plan" && args.len() == 5 && args[4] == "--legacy-wav" {
        legacy_wav = true;
    } else if args.len() != 4 {
        return Err("Numero di argomenti non valido".into());
    }
    if args[1] == "verify-stems" {
        let info = vf_core::wav::verify_folder(&root, Path::new(&args[3]))?;
        println!(
            "{}",
            serde_json::json!({"status":"verified", "frames": info.frames,
                   "sampleRate": info.sample_rate, "channels": info.channels, "stems": 6})
        );
        return Ok(0);
    }
    let input = Path::new(&args[3])
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !input.starts_with(&root) {
        return Err("La richiesta deve stare nella root del progetto".into());
    }
    let length = input.metadata().map_err(|error| error.to_string())?.len();
    if length > 1024 * 1024 {
        return Err("Richiesta JSON oltre 1 MiB".into());
    }
    let bytes = std::fs::read(input).map_err(|error| error.to_string())?;
    let spec: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    let job = vf_core::job::validate(&spec)?;
    if args[1] == "reserve" {
        let request = vf_core::job::reserve_job(&job, &root)?;
        println!(
            "{}",
            serde_json::json!({"status":"reserved", "request": vf_core::job::display(&request)})
        );
        return Ok(0);
    }
    if is_run {
        let mut result = if legacy_wav {
            vf_core::runner::run_job(&job, &root)?
        } else {
            vf_core::runner::run_job_direct(&job, &root)?
        };
        let output = root
            .join("collections")
            .join(&job.job_id)
            .join("result.json");
        if export_after_run && result["counts"]["complete"].as_u64().unwrap_or(0) > 0 {
            result["voicefollowing"] = vf_core::vf_export::export(&root, &output, &job.job_id)?;
            let content =
                serde_json::to_string_pretty(&result).map_err(|error| error.to_string())? + "\n";
            if std::fs::read(&output).map_err(|error| error.to_string())? != content.as_bytes() {
                vf_core::storage::atomic_write(&root, &output, content.as_bytes())?;
            }
        }
        println!(
            "{}",
            serde_json::json!({"job_id":job.job_id,"status":result["status"],
            "report":vf_core::job::display(&output),"counts":result["counts"],
            "voicefollowing":result.get("voicefollowing")})
        );
        return Ok(if result["status"] == "complete" { 0 } else { 2 });
    }
    let result = if args[1] == "plan" {
        if legacy_wav { vf_core::job::plan_job(&job, &root)? }
        else { vf_core::job::plan_job_direct(&job, &root)? }
    } else {
        vf_core::job::normalized_request(&job)
    };
    let mut output = io::BufWriter::new(io::stdout().lock());
    serde_json::to_writer_pretty(&mut output, &result).map_err(|error| error.to_string())?;
    output.write_all(b"\n").map_err(|error| error.to_string())?;
    Ok(0)
}

fn main() {
    match run() {
        Ok(code) if code != 0 => std::process::exit(code),
        Ok(_) => {}
        Err(error) => {
            eprintln!("{}", serde_json::json!({"status": "error", "error": error}));
            std::process::exit(1);
        }
    }
}
