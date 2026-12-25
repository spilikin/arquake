use std::io;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use tokio::sync::oneshot;

/// Time to say goodbye when the game ends.
const GOODBYE: Duration = Duration::from_millis(500);

/// A thread that runs async code until this is dropped.
pub struct Worker {
    stop: Option<oneshot::Sender<()>>,
    done: mpsc::Receiver<()>,
}

impl Worker {
    /// The task gets a signal to end itself.
    pub fn start<F>(
        task: impl FnOnce(oneshot::Receiver<()>) -> F + Send + 'static,
    ) -> io::Result<Self>
    where
        F: Future<Output = ()>,
    {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (stop, stopped) = oneshot::channel();
        let (sender, done) = mpsc::channel();
        thread::Builder::new()
            .name("internet".into())
            .spawn(move || {
                runtime.block_on(task(stopped));
                // Lookups of names can hang for a while. Nobody needs them.
                runtime.shutdown_background();
                drop(sender);
            })?;
        Ok(Self {
            stop: Some(stop),
            done,
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        drop(self.stop.take());
        let _ = self.done.recv_timeout(GOODBYE);
    }
}
