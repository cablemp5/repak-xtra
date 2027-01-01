use discord_rich_presence::{activity, DiscordIpc, DiscordIpcClient};
use log::info;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const DISCORD_APP_ID: &str = "1563325728416604231"; // repakxtra: its own Discord app (name, icon and the repakxtra_logo art asset)

// repakxtra: one logo for every accent: its asset key is uploaded under the app's Rich Presence Art Assets
const LOGO_ASSET: &str = "repakxtra_logo";
const GET_URL: &str = "https://github.com/cablemp5/repak-xtra/releases/latest";
const DISCORD_INVITE: &str = "https://discord.gg/C7geHdWBP5";

// repakxtra: one worker owns the Discord pipe, whose reads have no timeout: a silent Discord stalls only it, and jobs keep their order
type Job = Box<dyn FnOnce(&mut Option<DiscordIpcClient>) + Send>;

pub struct DiscordPresenceManager {
    jobs: std::sync::mpsc::Sender<Job>,
    enabled: Arc<AtomicBool>,
    start_timestamp: i64,
    current_theme: Mutex<String>,
    current_line: Mutex<Option<String>>,
}

fn open(client: &mut Option<DiscordIpcClient>) -> Result<(), String> {
    if client.is_some() {
        return Ok(());
    }
    info!("Connecting to Discord...");
    let mut c = DiscordIpcClient::new(DISCORD_APP_ID);
    c.connect().map_err(|e| format!("Failed to connect to Discord: {e}"))?;
    info!("Connected to Discord Rich Presence");
    *client = Some(c);
    Ok(())
}

impl DiscordPresenceManager {
    pub fn new() -> Self {
        let start_timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let (jobs, inbox) = std::sync::mpsc::channel::<Job>();
        let _ = std::thread::Builder::new().name("discord-presence".into()).spawn(move || {
            let mut client: Option<DiscordIpcClient> = None;
            for job in inbox {
                job(&mut client);
            }
        });

        Self {
            jobs,
            enabled: Arc::new(AtomicBool::new(false)),
            start_timestamp,
            current_theme: Mutex::new("default".to_string()),
            current_line: Mutex::new(None),
        }
    }

    fn queue(&self, job: impl FnOnce(&mut Option<DiscordIpcClient>) + Send + 'static) {
        let _ = self.jobs.send(Box::new(job));
    }

    /// Set the color theme for the Discord logo
    /// This will be applied immediately if connected
    pub fn set_theme(&self, theme: &str) {
        if std::mem::replace(&mut *self.current_theme.lock(), theme.to_string()) == theme {
            return; // every settings save sets it, and the same status is not sent again
        }
        info!("Discord theme set to: {}", theme);

        let line = { self.current_line.lock().clone() };
        if let Some(line) = line {
            let _ = self.set_activity(&line);
        }
    }

    /// Get the current theme
    pub fn get_theme(&self) -> String {
        self.current_theme.lock().clone()
    }

    /// Connects on the worker (a handshake Discord can hold up for tens of seconds). A failure is logged there.
    pub fn connect(&self) -> Result<(), String> {
        self.enabled.store(true, Ordering::SeqCst);
        let enabled = self.enabled.clone();
        self.queue(move |client| {
            if enabled.load(Ordering::SeqCst) {
                if let Err(e) = open(client) {
                    log::warn!("[Discord] {e}");
                }
            }
        });
        Ok(())
    }

    pub fn disconnect(&self) -> Result<(), String> {
        self.enabled.store(false, Ordering::SeqCst);
        *self.current_line.lock() = None;
        self.queue(|client| {
            if let Some(mut c) = client.take() {
                info!("Disconnecting from Discord...");
                let _ = c.clear_activity();
                let _ = c.close();
            }
        });
        Ok(())
    }

    pub fn is_connected(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    /// The one line under the app's name on a profile (the frontend's custom/discordStatus.ts writes it)
    pub fn set_activity(&self, line: &str) -> Result<(), String> {
        *self.current_line.lock() = Some(line.to_string());
        let (line, start) = (line.to_string(), self.start_timestamp);
        let enabled = self.enabled.clone();
        self.queue(move |client| {
            if !enabled.load(Ordering::SeqCst) {
                return;
            }
            // self-heal: a connection dropped or never made is opened again first
            if let Err(e) = open(client) {
                log::warn!("[Discord] {e}");
                return;
            }
            let Some(c) = client.as_mut() else { return };
            let app = crate::xtra_edition::APP_NAME;
            let hover = format!("{app} {}, a Marvel Rivals mod manager", crate::xtra_update::version());
            let get = format!("Get {app}");
            let activity_builder = activity::Activity::new()
                .details(&line)
                .timestamps(activity::Timestamps::new().start(start))
                .assets(activity::Assets::new().large_image(LOGO_ASSET).large_text(&hover))
                .buttons(vec![activity::Button::new(&get, GET_URL), activity::Button::new("Join the Discord", DISCORD_INVITE)]);
            // read Discord's reply too: unread replies pile up in the pipe until Discord drops the connection
            if let Err(e) = c.set_activity(activity_builder).and_then(|_| c.recv().map(|_| ())) {
                *client = None; // reopened on the next update
                log::warn!("[Discord] Failed to set activity: {e}");
            }
        });
        Ok(())
    }

    /// Until the library loads and the frontend sends its line
    pub fn set_idle(&self) -> Result<(), String> {
        self.set_activity("Loading the library")
    }

    pub fn clear_activity(&self) -> Result<(), String> {
        self.queue(|client| {
            if let Some(c) = client.as_mut() {
                let _ = c.clear_activity().and_then(|_| c.recv().map(|_| ()));
            }
        });
        Ok(())
    }
}

impl Default for DiscordPresenceManager {
    fn default() -> Self {
        Self::new()
    }
}

pub type SharedDiscordPresence = Arc<DiscordPresenceManager>;

pub fn create_discord_manager() -> SharedDiscordPresence {
    Arc::new(DiscordPresenceManager::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unchanged_theme_sends_nothing() {
        let (jobs, inbox) = std::sync::mpsc::channel::<Job>();
        let m = DiscordPresenceManager { jobs, ..DiscordPresenceManager::new() };
        m.set_activity("Browsing").unwrap();
        m.set_theme("red");
        assert_eq!((inbox.try_iter().count(), m.get_theme().as_str()), (2, "red"), "the status, and again for the new theme");
        m.set_theme("red");
        assert_eq!(inbox.try_iter().count(), 0);
    }
}
