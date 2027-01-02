#[cfg(windows)]
mod window;

#[cfg(windows)]
use std::io::{BufRead, BufReader, Read, Write};
#[cfg(windows)]
use std::process::{Child, Command, Stdio};
#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::time::Duration;
#[cfg(windows)]
use tokio::sync::oneshot;

#[cfg(windows)]
pub(crate) const FLAG: &str = "--monochrome-check";

#[cfg(windows)]
const GOODBYE: Duration = Duration::from_secs(3);

#[cfg(windows)]
static IS_OVER: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
#[derive(serde::Deserialize, serde::Serialize)]
struct Message {
    token: Option<String>,
    error: Option<String>,
}

#[cfg(windows)]
pub(crate) struct Challenge {
    child: Option<Child>,
    result: oneshot::Receiver<Result<String, String>>,
}

#[cfg(windows)]
impl Challenge {
    pub(crate) fn open() -> Result<Self, String> {
        let executable = std::env::current_exe().map_err(|error| format!("Couldn't find Mochy to open Monochrome verification: {error}"))?;
        let mut child = Command::new(executable)
            .arg(FLAG)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("Couldn't open Monochrome verification: {error}"))?;
        let output = child.stdout.take().ok_or("Couldn't read the Monochrome verification window.")?;
        let (send, result) = oneshot::channel();
        std::thread::spawn(move || {
            let answer = BufReader::new(output)
                .lines()
                .map_while(Result::ok)
                .find_map(|line| serde_json::from_str::<Message>(&line).ok());
            let result = match answer {
                Some(Message { token: Some(token), .. }) if !token.is_empty() => Ok(token),
                Some(Message { error: Some(error), .. }) => Err(error),
                _ => Err("Monochrome verification closed before it was completed.".into()),
            };
            let _ = send.send(result);
        });
        Ok(Self { child: Some(child), result })
    }

    pub(crate) async fn token(mut self) -> Result<String, String> {
        (&mut self.result).await.map_err(|_| "The Monochrome verification window stopped unexpectedly.".to_string())?
    }
}

#[cfg(windows)]
impl Drop for Challenge {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else { return };
        drop(child.stdin.take());
        std::thread::spawn(move || {
            let step = Duration::from_millis(50);
            for _ in 0..GOODBYE.as_millis() / step.as_millis() {
                if !matches!(child.try_wait(), Ok(None)) {
                    return;
                }
                std::thread::sleep(step);
            }
            let _ = child.kill();
            let _ = child.wait();
        });
    }
}

#[cfg(windows)]
pub(crate) fn run() {
    IS_OVER.store(false, Ordering::Relaxed);
    std::thread::spawn(|| {
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        IS_OVER.store(true, Ordering::Relaxed);
    });
    match window::show(&is_over) {
        Ok(token) => say(&Message { token: Some(token), error: None }),
        Err(error) => say(&Message { token: None, error: Some(error) }),
    }
}

#[cfg(windows)]
fn is_over() -> bool {
    IS_OVER.load(Ordering::Relaxed)
}

#[cfg(windows)]
fn say(message: &Message) {
    let Ok(line) = serde_json::to_string(message) else { return };
    let mut output = std::io::stdout().lock();
    let _ = writeln!(output, "{line}").and_then(|()| output.flush());
}
