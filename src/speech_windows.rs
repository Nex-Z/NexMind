use super::*;
use windows::{
    Win32::{
        Media::Speech::*,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
    },
    core::BSTR,
};

struct Apartment;
impl Apartment {
    fn open() -> SpeechResult<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

pub(super) fn voices() -> SpeechResult<Vec<Voice>> {
    let _com = Apartment::open()?;
    unsafe {
        let speaker: ISpeechVoice = CoCreateInstance(&SpVoice, None, CLSCTX_INPROC_SERVER)?;
        let tokens = speaker.GetVoices(&BSTR::new(), &BSTR::new())?;
        let mut voices = Vec::new();
        for i in 0..tokens.Count()?.min(4096) {
            let token = tokens.Item(i)?;
            voices.push(Voice {
                id: token.Id()?.to_string(),
                label: token.GetDescription(0)?.to_string(),
                description: "Windows".into(),
            });
        }
        Ok(voices)
    }
}
pub(super) fn speak(
    text: &str,
    selected: Option<&str>,
    stop: &AtomicBool,
    output: Option<&std::path::Path>,
) -> SpeechResult<()> {
    let _com = Apartment::open()?;
    unsafe {
        let speaker: ISpeechVoice = CoCreateInstance(&SpVoice, None, CLSCTX_INPROC_SERVER)?;
        if let Some(id) = selected {
            let voices = speaker.GetVoices(&BSTR::new(), &BSTR::new())?;
            let mut found = false;
            for i in 0..voices.Count()?.min(4096) {
                let candidate = voices.Item(i)?;
                if candidate.Id()?.to_string() == id {
                    speaker.putref_Voice(&candidate)?;
                    found = true;
                    break;
                }
            }
            if !found {
                return Err("所选系统声音已不可用".into());
            }
        }
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let stream = if let Some(path) = output {
            use windows::core::Interface;
            let file: ISpeechFileStream =
                CoCreateInstance(&SpFileStream, None, CLSCTX_INPROC_SERVER)?;
            file.Open(
                &BSTR::from(path.to_str().ok_or("无效的临时文件路径")?),
                SSFMCreateForWrite,
                false.into(),
            )?;
            speaker.putref_AudioOutputStream(&file.cast::<ISpeechBaseStream>()?)?;
            Some(file)
        } else {
            None
        };
        let start = std::time::Instant::now();
        let flags = SpeechVoiceSpeakFlags(SVSFlagsAsync.0 | SVSFIsNotXML.0);
        speaker.Speak(&BSTR::from(text), flags)?;
        while !speaker.WaitUntilDone(60)?.as_bool() {
            let timeout = output.is_some() && start.elapsed() > std::time::Duration::from_secs(30);
            if stop.load(Ordering::Acquire) || timeout {
                speaker.Speak(
                    &BSTR::new(),
                    SpeechVoiceSpeakFlags(SVSFPurgeBeforeSpeak.0 | flags.0),
                )?;
                if timeout {
                    return Err("朗读合成超时".into());
                }
                break;
            }
        }
        drop(speaker);
        if let Some(stream) = stream {
            stream.Close()?;
        }
    }
    Ok(())
}
