//! `tinyasr-hear MODEL.tzf SILERO.onnx THREADS [live]`: reads `transcribe <id> <samples> <language>` and the samples (16 kHz mono, 32-bit
//! floats) and answers with a line of JSON, as quickai-whisper and `quickai-voice --hear` do. `live` uses the
//! library's live dictation (sound handed over 100 ms at a time) in place of its pass over a finished recording.
use std::io::{BufRead, Read, Write};
use std::time::Instant;

fn joined(text: &mut String, words: &[tinyasr::Word]) {
    for w in words {
        if !text.is_empty() && !w.join {
            text.push(' ');
        }
        text.push_str(&w.text);
    }
}

fn json(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if c < ' ' => out.push(' '),
            c => out.push(c),
        }
    }
    out + "\""
}

fn recording(models: &tinyasr::Models, lang: &str, sound: &[f32]) -> Result<String, String> {
    let mut t = tinyasr::Transcription::new(models, lang, tinyasr::DEFAULT_BEAM)?;
    t.push(sound);
    t.finish();
    let mut text = String::new();
    for words in t {
        joined(&mut text, &words);
    }
    Ok(text)
}

fn live(models: &tinyasr::Models, lang: &str, sound: &[f32]) -> Result<String, String> {
    let mut s = tinyasr::Session::new(models, lang, Default::default())?;
    let mut text = String::new();
    let mut take = |events: Vec<tinyasr::Event>| {
        for e in events {
            if let tinyasr::Event::Commit(words) = e {
                joined(&mut text, &words);
            }
        }
    };
    for chunk in sound.chunks(1600) {
        take(s.push(chunk));
    }
    take(s.finish());
    Ok(text)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut models = tinyasr::Models::load_file(&args[1], &args[2]).expect("the model");
    models.set_threads(args[3].parse().expect("a number of threads"));
    let is_live = args.get(4).is_some_and(|a| a == "live");
    println!("{{\"ready\":true,\"version\":\"{}\"}}", tinyasr::version());
    let mut input = std::io::stdin().lock();
    let mut line = String::new();
    while input.read_line(&mut line).is_ok_and(|n| n > 0) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let ["transcribe", id, samples, lang] = parts[..] else {
            break;
        };
        let mut bytes = vec![0; samples.parse::<usize>().expect("a number of samples") * 4];
        input.read_exact(&mut bytes).expect("the samples");
        let sound: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        let start = Instant::now();
        let said = if is_live {
            live(&models, lang, &sound)
        } else {
            recording(&models, lang, &sound)
        };
        let ms = start.elapsed().as_millis();
        match said {
            Ok(text) => println!("{{\"id\":{id},\"text\":{},\"ms\":{ms}}}", json(&text)),
            Err(e) => println!("{{\"id\":{id},\"error\":{}}}", json(&e)),
        }
        std::io::stdout().flush().expect("the output");
        line.clear();
    }
}
