//! Kurzlebige macOS-Hilfsprozesse. Keine System- oder Energieeinstellungen
//! verändern. Beim Schließen der Freigabe endet der jeweilige Prozess.
use std::io::{self, Write};
use std::process::{Child, Command, Stdio};

pub struct Helper(Child);

impl Helper {
    /// Die Freigabe darf bei einem Absturz nicht als verwaister Prozess
    /// weiter auf den später womöglich anderweitig belegten Port zeigen.
    /// Der Mac schließt dann das Schreibende der Pipe. Die Shell beendet
    /// ausschließlich ihren eigenen Job, nie eine gespeicherte fremde PID.
    /// Programm und Argumente sind separate Werte, kein erzeugter Shelltext.
    pub(super) fn linked(target: &Command) -> io::Result<Self> {
        const GUARD: &str = r#"
            "$@" </dev/null &
            pid=$!
            while IFS= read -r pulse; do kill -0 "$pid" || exit 1; done
            kill -KILL %1
            wait "$pid"
        "#;
        Command::new("/bin/bash")
            .env_remove("BASH_ENV")
            .envs(target.get_envs().filter_map(|(k, v)| Some((k, v?))))
            .args(["--noprofile", "--norc", "-c", GUARD, "kerzen-watch"])
            .arg(target.get_program())
            .args(target.get_args())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(Self)
    }

    pub fn running(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
            && self
                .0
                .stdin
                .as_mut()
                .is_none_or(|pipe| pipe.write_all(b"\n").is_ok())
    }

    pub fn keep_awake() -> io::Result<Self> {
        // -s gilt nur am Strom. Kein -d (Display), kein -u (Nutzeraktivität).
        // -w löst die Sperre auch bei einem unerwarteten Ende der App.
        Command::new("/usr/bin/caffeinate")
            .args(["-s", "-w"])
            .arg(std::process::id().to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(Self)
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        // Bei einer Pipe bewirkt EOF dieselbe Bereinigung wie ein App-Absturz.
        if self.0.stdin.take().is_none() {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn closing_the_pipe_stops_only_the_linked_child() {
        let mut service = Helper::linked(Command::new("/bin/sleep").arg("4")).unwrap();
        assert!(service.running());
        let start = Instant::now();
        drop(service.0.stdin.take());
        let status = service.0.wait().unwrap();
        assert_eq!(status.code(), Some(137));
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn a_stopped_service_is_detected_and_arguments_stay_separate() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("mit Leerzeichen $1");
        let mut done = Helper::linked(Command::new("/usr/bin/touch").arg(&marker)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while done.running() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(marker.exists());
        assert!(!done.running());
    }
}
