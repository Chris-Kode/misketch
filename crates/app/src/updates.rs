//! Self-update: release builds check for a newer version on launch, on a
//! background thread; when one is out, it downloads and installs quietly and
//! the top bar offers "Version X is ready. Restart to update". The
//! `app.check_for_updates` command checks on demand and reports progress and
//! errors in the same place. Debug builds never offer updates. Nothing here
//! ever blocks the interface.

use gpui::{App, AppContext, Context, Entity, Global, SharedString};
use misketch_update::{Release, Updater};

/// Where updating stands, as the top bar shows it.
#[derive(Clone, Debug, Default)]
pub enum UpdateState {
    /// Nothing to show.
    #[default]
    Idle,
    /// A check the person asked for is running.
    Checking,
    /// A newer version is downloading; the fraction done.
    Downloading(f32),
    /// A newer version is installed and starts on restart.
    Ready(SharedString),
    /// The person's check found nothing newer (shown briefly).
    UpToDate,
    /// Checking or installing failed; the message says what to do next.
    Failed(SharedString),
}

impl UpdateState {
    /// The words the top bar shows, if any.
    pub fn message(&self) -> Option<SharedString> {
        match self {
            Self::Idle => None,
            Self::Checking => Some("Checking for updates…".into()),
            Self::Downloading(fraction) => {
                Some(format!("Downloading update {}%", (fraction * 100.).round()).into())
            }
            Self::Ready(version) => {
                Some(format!("Version {version} is ready. Restart to update").into())
            }
            Self::UpToDate => Some("misketch is up to date".into()),
            Self::Failed(message) => Some(message.clone()),
        }
    }
}

/// The app-wide update state. Views observe [`Updates::entity`].
pub struct Updates {
    state: UpdateState,
}

struct GlobalUpdates(Entity<Updates>);

impl Global for GlobalUpdates {}

impl Updates {
    /// Installs the update state and, in release builds, starts the quiet
    /// check. Call once at startup.
    pub fn init(cx: &mut App) {
        let entity = cx.new(|_| Updates {
            state: UpdateState::Idle,
        });
        cx.set_global(GlobalUpdates(entity.clone()));
        if !cfg!(debug_assertions) {
            entity.update(cx, |updates, cx| updates.check(Quiet::Yes, cx));
        }
    }

    /// The shared update state, to observe and read.
    pub fn entity(cx: &App) -> Entity<Updates> {
        cx.global::<GlobalUpdates>().0.clone()
    }

    /// Where updating stands.
    pub fn state(&self) -> &UpdateState {
        &self.state
    }

    /// Restarts into the installed version (when [`UpdateState::Ready`]).
    pub fn restart(&mut self, cx: &mut Context<Self>) {
        let updater = Updater::new(env!("CARGO_PKG_VERSION"));
        // Returns only if the new version could not start.
        let Err(error) = updater.restart();
        self.set(UpdateState::Failed(error.to_string().into()), cx);
    }

    fn set(&mut self, state: UpdateState, cx: &mut Context<Self>) {
        // Answers to a check leave by themselves, like toasts.
        if matches!(state, UpdateState::UpToDate | UpdateState::Failed(_)) {
            cx.spawn(async move |updates, cx| {
                cx.background_executor()
                    .timer(crate::components::toast::TOAST_DURATION)
                    .await;
                updates
                    .update(cx, |updates, cx| {
                        if matches!(
                            updates.state,
                            UpdateState::UpToDate | UpdateState::Failed(_)
                        ) {
                            updates.state = UpdateState::Idle;
                            cx.notify();
                        }
                    })
                    .ok();
            })
            .detach();
        }
        self.state = state;
        cx.notify();
    }

    fn check(&mut self, quiet: Quiet, cx: &mut Context<Self>) {
        if matches!(
            self.state,
            UpdateState::Checking | UpdateState::Downloading(_)
        ) {
            return;
        }
        if quiet == Quiet::No {
            self.set(UpdateState::Checking, cx);
        }
        let (progress, progress_updates) = async_channel::unbounded::<f32>();
        let work = cx.background_executor().spawn(async move {
            let updater = Updater::new(env!("CARGO_PKG_VERSION"));
            let Some(release) = updater.check().map_err(|error| error.to_string())? else {
                return Ok(None);
            };
            progress.send_blocking(0.).ok();
            install(&updater, &release, &progress)?;
            Ok::<_, String>(Some(release.version.to_string()))
        });
        // Progress arrives while the work runs; the loop ends when the
        // work finishes and drops its sender.
        cx.spawn(async move |updates, cx| {
            while let Ok(fraction) = progress_updates.recv().await {
                let downloading = UpdateState::Downloading(fraction);
                if updates
                    .update(cx, |updates, cx| updates.set(downloading, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |updates, cx| {
            let outcome = work.await;
            updates
                .update(cx, |updates, cx| {
                    let state = match outcome {
                        Ok(Some(version)) => UpdateState::Ready(version.into()),
                        Ok(None) if quiet == Quiet::No => UpdateState::UpToDate,
                        Err(message) if quiet == Quiet::No => UpdateState::Failed(message.into()),
                        Ok(None) | Err(_) => UpdateState::Idle,
                    };
                    updates.set(state, cx);
                })
                .ok();
        })
        .detach();
    }
}

/// Whether a check reports "up to date" and errors (asked for) or stays
/// silent unless there is something to install (on launch).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Quiet {
    Yes,
    No,
}

fn install(
    updater: &Updater,
    release: &Release,
    progress: &async_channel::Sender<f32>,
) -> Result<(), String> {
    updater
        .install(release, |step| {
            progress.send_blocking(step.fraction()).ok();
        })
        .map_err(|error| error.to_string())
}

/// Runs the `app.check_for_updates` command: a check the person asked for.
/// Debug builds say updates are off instead of offering one.
pub fn check_now(cx: &mut App) {
    let entity = Updates::entity(cx);
    entity.update(cx, |updates, cx| {
        if cfg!(debug_assertions) {
            updates.set(
                UpdateState::Failed(
                    "Updates are off in development builds. Install a release to update.".into(),
                ),
                cx,
            );
        } else {
            updates.check(Quiet::No, cx);
        }
    });
}
