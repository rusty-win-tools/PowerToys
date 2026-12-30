use crate::{
    platform::{self, Windows},
    session::{Action, Engine, Now, Power, Process, Record, Session},
};
use pulse_ui::{Latest, egui::Context};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

pub enum Command {
    Control(Action),
    ListApps,
}

#[derive(Clone, Default)]
pub struct Status {
    pub session: Option<Session>,
    pub power: Power,
    pub history: VecDeque<Record>,
    pub problem: Option<String>,
    pub apps: Option<Result<Arc<[Process]>, String>>,
    completed: u64,
}

pub struct Worker {
    pub status: Status,
    latest: Arc<Latest<Status>>,
    task: Option<JoinHandle<()>>,
    sender: Option<SyncSender<Command>>,
    sent: u64,
}

impl Worker {
    pub fn new(ctx: &Context) -> Result<Self, String> {
        let latest = Latest::new(ctx);
        let output = latest.clone();
        let (sender, commands) = mpsc::sync_channel(1);
        let task = thread::Builder::new()
            .name("Power request".into())
            .spawn(move || run(commands, output))
            .map_err(|e| format!("Can't start the power monitor: {e}"))?;
        Ok(Self {
            status: Status::default(),
            latest,
            task: Some(task),
            sender: Some(sender),
            sent: 0,
        })
    }

    pub fn update(&mut self) -> Result<(), String> {
        if self.task.as_ref().is_some_and(JoinHandle::is_finished) {
            return Err("The power monitor ended unexpectedly. No request is running.".into());
        }
        if let Some(status) = self.latest.take() {
            self.status = status;
        }
        Ok(())
    }

    pub fn pending(&self) -> bool {
        self.sent != self.status.completed
    }

    pub fn submit(&mut self, command: Command) -> Result<(), String> {
        if self.pending() {
            return Err("Waiting for Windows. Please try again in a moment.".into());
        }
        self.sender
            .as_ref()
            .expect("worker sender")
            .try_send(command)
            .map_err(|_| "Can't reach the power monitor. Try restarting Awake.".to_string())?;
        self.sent += 1;
        Ok(())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(task) = self.task.take() {
            let _ = task.join();
        }
    }
}

// The request and both stop conditions live here, not on the window's repaint clock.
fn run(commands: Receiver<Command>, output: Arc<Latest<Status>>) {
    let mut engine = Engine::new(Windows);
    let mut status = Status::default();
    let mut command = None;
    loop {
        status.power = platform::power();
        let now = Now::read();
        let problem = engine.poll(now, status.power).err();
        if let Some(cmd) = command.take() {
            status.completed += 1;
            status.apps = None;
            status.problem = None;
            match cmd {
                Command::Control(action) => {
                    status.problem = engine.apply(action, now, status.power).err();
                }
                Command::ListApps if engine.current().is_none() => {
                    status.apps = Some(
                        platform::processes()
                            .map(Arc::from)
                            .map_err(|e| format!("Can't list processes: {e}")),
                    );
                }
                Command::ListApps => {
                    status.problem = Some("Stop the session before choosing an app.".into());
                }
            }
        }
        if problem.is_some() {
            status.problem = problem;
        }
        status.session = engine.current().cloned();
        status.history.clone_from(&engine.history);
        let wait = match &status.session {
            Some(session) => session
                .remaining(Now::read())
                .unwrap_or(Duration::MAX)
                .min(Duration::from_secs(1)),
            None => Duration::from_secs(5),
        };
        output.post(status.clone());
        match commands.recv_timeout(wait) {
            Ok(cmd) => command = Some(cmd),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}
