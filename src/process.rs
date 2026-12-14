use std::{
    io::{Read, Write},
    path::Path,
    process::{Child, Command, Output, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub fn command(exe: &Path) -> Command {
    let mut command = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

pub struct OwnedChild {
    pub child: Child,
    #[cfg(windows)]
    job: Option<Job>,
}

pub fn spawn_owned(mut command: Command) -> Result<OwnedChild, String> {
    let child = command
        .spawn()
        .map_err(|error| format!("无法启动组件：{error}"))?;
    let mut owned = OwnedChild {
        child,
        #[cfg(windows)]
        job: None,
    };
    #[cfg(windows)]
    {
        owned.job =
            Some(Job::attach(&owned.child).map_err(|error| format!("无法限制组件进程：{error}"))?);
    }
    Ok(owned)
}

impl Drop for OwnedChild {
    fn drop(&mut self) {
        #[cfg(windows)]
        drop(self.job.take());
        stop(&mut self.child);
    }
}

pub fn capture(
    mut command: Command,
    input: Option<Vec<u8>>,
    timeout: Duration,
    limit: usize,
) -> Result<Output, String> {
    let deadline = Instant::now() + timeout;
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("无法启动组件：{error}"))?;
    #[cfg(windows)]
    let _job = Job::attach(&child).map_err(|error| {
        stop(&mut child);
        format!("无法限制组件进程：{error}")
    })?;
    if let Some(input) = input {
        let mut stdin = child.stdin.take().expect("piped stdin");
        thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let stdout = read_limited(child.stdout.take().expect("piped stdout"), limit);
    let stderr = read_limited(child.stderr.take().expect("piped stderr"), 128 * 1024);
    match (|| {
        let stdout = recv(stdout, deadline)?;
        let stderr = recv(stderr, deadline)?;
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
                break status;
            }
            if Instant::now() >= deadline {
                return Err("组件执行超时".to_owned());
            }
            thread::sleep(Duration::from_millis(10));
        };
        Ok(Output {
            status,
            stdout,
            stderr,
        })
    })() {
        Ok(output) => Ok(output),
        Err(error) => {
            stop(&mut child);
            Err(error)
        }
    }
}

fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn read_limited(
    pipe: impl Read + Send + 'static,
    limit: usize,
) -> mpsc::Receiver<Result<Vec<u8>, String>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = pipe
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())
            .and_then(|len| {
                if len > limit {
                    Err("组件输出超出大小上限".to_owned())
                } else {
                    Ok(bytes)
                }
            });
        let _ = tx.send(result);
    });
    rx
}

fn recv(rx: mpsc::Receiver<Result<Vec<u8>, String>>, deadline: Instant) -> Result<Vec<u8>, String> {
    rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|error| match error {
            mpsc::RecvTimeoutError::Timeout => "组件执行超时".to_owned(),
            mpsc::RecvTimeoutError::Disconnected => "组件输出读取失败".to_owned(),
        })?
}

#[cfg(windows)]
struct Job(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Job {
    fn attach(child: &Child) -> windows::core::Result<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{
            Foundation::HANDLE,
            System::JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject,
            },
        };
        unsafe {
            let job = Self(CreateJobObjectW(None, None)?);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )?;
            AssignProcessToJobObject(job.0, HANDLE(child.as_raw_handle()))?;
            Ok(job)
        }
    }
}

#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}
