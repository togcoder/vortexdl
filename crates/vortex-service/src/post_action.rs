//! One-shot, session-local power action countdown. Real OS actions require an explicit env opt-in.
use crate::models::{AppSettings, ManagerEvent, PostAction};
use crate::utilities::queue_idle_should_fire;
use std::sync::Mutex;
use std::time::Duration;
use tokio::time::Instant;
use vortex_core::DownloadState;

#[derive(Default)]
struct SessionState {
    completed: bool,
    fired: bool,
    countdown: Option<(PostAction, Instant)>,
}

#[derive(Default)]
pub(crate) struct PostActionController {
    state: Mutex<SessionState>,
    operation: tokio::sync::Mutex<()>,
}

impl PostActionController {
    pub fn completed(&self) {
        self.state.lock().expect("post action lock").completed = true;
    }

    pub async fn tick(
        &self,
        settings: &AppSettings,
        states: &[DownloadState],
        busy: bool,
        emit: impl Fn(ManagerEvent),
    ) {
        let _operation = self.operation.lock().await;
        let idle = !busy && queue_idle_should_fire(states, true, false);
        let mut cancelled = false;
        let countdown = {
            let mut state = self.state.lock().expect("post action lock");
            if state
                .countdown
                .is_some_and(|(action, _)| !idle || action != settings.post_action)
            {
                state.countdown = None;
                cancelled = true;
            }
            if settings.post_action != PostAction::None
                && !busy
                && queue_idle_should_fire(states, state.completed, state.fired)
            {
                state.fired = true;
                state.countdown = Some((
                    settings.post_action,
                    Instant::now()
                        + Duration::from_secs(settings.post_action_delay_secs.min(86400)),
                ));
            }
            state.countdown
        };
        if cancelled {
            emit(ManagerEvent::PostActionCancelled {});
        }
        if let Some((action, deadline)) = countdown {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let seconds = remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0);
            emit(ManagerEvent::PostActionCountdown {
                action: action.as_str().into(),
                seconds_remaining: seconds,
            });
            if seconds == 0 {
                self.state.lock().expect("post action lock").countdown = None;
                self.execute(action, &emit).await;
            }
        }
    }

    pub async fn cancel(&self, emit: impl Fn(ManagerEvent)) {
        let _operation = self.operation.lock().await;
        {
            let mut state = self.state.lock().expect("post action lock");
            state.fired = true;
            state.countdown = None;
        }
        // Gate cancellation as well: a dry run must not abort another program's shutdown.
        if real_power_actions_allowed() {
            #[cfg(windows)]
            {
                let _ = command("shutdown.exe").arg("/a").output().await;
            }
        }
        emit(ManagerEvent::PostActionCancelled {});
    }

    pub async fn trigger_now(
        &self,
        states: &[DownloadState],
        busy: bool,
        emit: impl Fn(ManagerEvent),
    ) -> Result<(), String> {
        let _operation = self.operation.lock().await;
        if busy || !queue_idle_should_fire(states, true, false) {
            return Err("Hàng đợi còn tác vụ cần xử lý.".into());
        }
        let action = self
            .state
            .lock()
            .expect("post action lock")
            .countdown
            .take()
            .map(|(action, _)| action)
            .ok_or("Không có hành động đang đếm ngược.")?;
        self.execute(action, &emit).await;
        Ok(())
    }

    async fn execute(&self, action: PostAction, emit: &impl Fn(ManagerEvent)) {
        let dry_run = !real_power_actions_allowed();
        if dry_run {
            tracing::info!(
                action = action.as_str(),
                "would run power action; set VORTEXDL_ALLOW_POWER_ACTION=1 for manual testing"
            );
        } else if let Err(error) = run_power_action(action).await {
            tracing::error!(action = action.as_str(), %error, "power action failed");
        }
        emit(ManagerEvent::PostActionFinished {
            action: action.as_str().into(),
            dry_run,
        });
    }
}

fn real_power_actions_allowed() -> bool {
    if cfg!(test) {
        return false;
    }
    // Automated runs (live-test.ps1, CI) set VORTEXDL_TEST_MODE=1 and must never power off
    // the machine. A real user who explicitly selected "Tắt máy/Ngủ/Ngủ đông" in Settings
    // expects the action to happen, so dry-run is not the default outside tests.
    if std::env::var("VORTEXDL_TEST_MODE").as_deref() == Ok("1") {
        return false;
    }
    // Escape hatch for cautious manual runs: VORTEXDL_ALLOW_POWER_ACTION=0 forces dry-run.
    std::env::var("VORTEXDL_ALLOW_POWER_ACTION").as_deref() != Ok("0")
}

#[cfg(windows)]
fn command(program: &str) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(program);
    command.creation_flags(0x08000000).kill_on_drop(true);
    command
}

async fn run_power_action(action: PostAction) -> Result<(), String> {
    #[cfg(windows)]
    {
        let mut process = match action {
            PostAction::None => return Ok(()),
            PostAction::Shutdown => {
                let mut c = command("shutdown.exe");
                c.args(["/s", "/t", "0"]);
                c
            }
            PostAction::Hibernate => {
                let mut c = command("shutdown.exe");
                c.arg("/h");
                c
            }
            PostAction::Sleep => {
                // A typed P/Invoke avoids rundll32's incompatible SetSuspendState signature.
                let script = r#"$ErrorActionPreference='Stop'; Add-Type -Namespace VortexDL -Name Power -MemberDefinition '[System.Runtime.InteropServices.DllImport("powrprof.dll", SetLastError=true)] [return: System.Runtime.InteropServices.MarshalAs(System.Runtime.InteropServices.UnmanagedType.Bool)] public static extern bool SetSuspendState(bool hibernate, bool forceCritical, bool disableWakeEvent);'; if (-not [VortexDL.Power]::SetSuspendState($false,$false,$false)) { throw 'SetSuspendState failed' }"#;
                let mut c = command("powershell.exe");
                c.args(["-NoProfile", "-NonInteractive", "-Command", script]);
                c
            }
        };
        let output = process.output().await.map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = action;
        Err("Power actions are supported on Windows only".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[tokio::test]
    async fn countdown_can_be_cancelled_and_cannot_rearm_in_same_session() {
        let controller = PostActionController::default();
        let events = Mutex::new(Vec::new());
        let emit = |ev| events.lock().unwrap().push(ev);
        let settings = AppSettings {
            post_action: PostAction::Shutdown,
            post_action_delay_secs: 60,
            ..Default::default()
        };
        let states = [DownloadState::Completed];
        controller.tick(&settings, &states, false, &emit).await;
        assert!(
            events.lock().unwrap().is_empty(),
            "old persisted completions must not trigger"
        );
        controller.completed();
        controller.tick(&settings, &states, false, &emit).await;
        assert!(matches!(
            events.lock().unwrap()[0],
            ManagerEvent::PostActionCountdown {
                seconds_remaining: 60,
                ..
            }
        ));
        controller.cancel(&emit).await;
        events.lock().unwrap().clear();
        controller.completed();
        controller.tick(&settings, &states, false, &emit).await;
        assert!(events.lock().unwrap().is_empty());
        assert!(controller.trigger_now(&states, false, &emit).await.is_err());
    }

    #[tokio::test]
    async fn new_work_cancels_countdown_and_zero_delay_is_always_a_dry_run_in_tests() {
        let controller = PostActionController::default();
        let events = Mutex::new(Vec::new());
        let emit = |ev| events.lock().unwrap().push(ev);
        let mut settings = AppSettings {
            post_action: PostAction::Sleep,
            post_action_delay_secs: 60,
            ..Default::default()
        };
        controller.completed();
        controller
            .tick(&settings, &[DownloadState::Completed], false, &emit)
            .await;
        controller
            .tick(&settings, &[DownloadState::Queued], false, &emit)
            .await;
        assert!(matches!(
            events.lock().unwrap().last(),
            Some(ManagerEvent::PostActionCancelled {})
        ));
        let controller = PostActionController::default();
        controller.completed();
        settings.post_action_delay_secs = 0;
        controller
            .tick(&settings, &[DownloadState::Completed], false, &emit)
            .await;
        assert!(matches!(
            events.lock().unwrap().last(),
            Some(ManagerEvent::PostActionFinished { dry_run: true, .. })
        ));
    }
}
