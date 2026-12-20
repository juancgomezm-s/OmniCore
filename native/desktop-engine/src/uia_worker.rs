//! An isolated, sequential UIA host. Each connection owns one process, one
//! COM apartment and one bounded request at a time. On transport failure or
//! cancellation the process is discarded; actions are never replayed.
use crate::{
    accessibility, indicator, operation,
    server::{Error, Result},
    uia_tree, user_input,
};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const REQUEST_LIMIT: usize = 64 * 1024;
const RESPONSE_LIMIT: usize = 4 * 1024 * 1024;
const MAX_WAIT: Duration = Duration::from_secs(8);

type Reply = mpsc::SyncSender<io::Result<Vec<u8>>>;
type Packet = (Vec<u8>, Reply);

fn read_frame(reader: &mut impl BufRead, limit: usize) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    reader
        .take((limit + 1) as u64)
        .read_until(b'\n', &mut bytes)?;
    if bytes.is_empty() {
        return Ok(None);
    }
    if bytes.len() > limit || bytes.last() != Some(&b'\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid worker frame",
        ));
    }
    Ok(Some(bytes))
}

pub(crate) struct Worker {
    child: Child,
    sender: Option<mpsc::SyncSender<Packet>>,
    io_thread: Option<thread::JoinHandle<()>>,
    request: u64,
    healthy: bool,
    tree: uia_tree::Tree,
}
impl Worker {
    pub(crate) fn start() -> Result<Self> {
        let _host = operation::span("worker.uia_host_spawn");
        let spawn = operation::span("worker.spawn");
        let executable = std::env::current_exe()
            .map_err(|_| failure("No se pudo localizar el proceso auxiliar."))?;
        let mut child = Command::new(executable)
            .arg("--uia-host")
            .arg(std::process::id().to_string())
            .arg(user_input::cookie().to_string())
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| failure("No se pudo iniciar el host de accesibilidad."))?;
        drop(spawn);
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let (sender, receiver) = mpsc::sync_channel::<Packet>(1);
        let io_thread = match thread::Builder::new()
            .name("omnidesktop-uia-pipe".into())
            .spawn(move || {
                while let Ok((request, reply)) = receiver.recv() {
                    let response = stdin
                        .write_all(&request)
                        .and_then(|_| stdin.flush())
                        .and_then(|_| read_frame(&mut stdout, RESPONSE_LIMIT))
                        .and_then(|frame| {
                            frame.ok_or_else(|| {
                                io::Error::new(io::ErrorKind::UnexpectedEof, "UIA host exited")
                            })
                        });
                    let disconnected = response.is_err();
                    if reply.send(response).is_err() || disconnected {
                        break;
                    }
                }
            }) {
            Ok(thread) => thread,
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(failure(
                    "No se pudo iniciar el canal del host de accesibilidad.",
                ));
            }
        };
        Ok(Self {
            child,
            sender: Some(sender),
            io_thread: Some(io_thread),
            request: 0,
            healthy: true,
            tree: uia_tree::Tree::default(),
        })
    }

    pub(crate) fn available(&mut self) -> bool {
        self.healthy && matches!(self.child.try_wait(), Ok(None))
    }

    pub(crate) fn call(&mut self, kind: &str, data: Value) -> Result<Value> {
        operation::check()?;
        let wait_limit = if kind == "form_wait_hint" {
            Duration::from_millis(data["budget_ms"].as_u64().unwrap_or(0).min(180) + 250)
        } else {
            MAX_WAIT
        };
        self.request += 1;
        let mut bytes = serde_json::to_vec(&json!({"id":self.request,"kind":kind,"data":data}))
            .map_err(|_| failure("No se pudo serializar la solicitud UIA."))?;
        bytes.push(b'\n');
        if bytes.len() > REQUEST_LIMIT {
            return Err(Error::new(
                "REQUEST_TOO_LARGE",
                "La solicitud UIA supera 64 KiB.",
            ));
        }
        let (reply, receiver) = mpsc::sync_channel(1);
        // The sender is never busy: calls are serialized. Pipe I/O happens off
        // the dispatch thread so a blocked provider cannot prevent cancellation.
        let mut submitted = false;
        let result = (|| -> Result<(Value, usize)> {
            self.sender
                .as_ref()
                .unwrap()
                .try_send((bytes, reply))
                .map_err(|_| failure("El canal del host UIA dejó de estar disponible."))?;
            submitted = true;
            let started = Instant::now();
            let wait = operation::span("worker.io_wait");
            let raw = loop {
                indicator::check()?;
                if started.elapsed() >= wait_limit {
                    return Err(Error::new("UIA_HOST_TIMEOUT", "El host UIA no respondió y se cerró.")
                        .context(json!({"automatic_retry":false,"action_may_have_completed":kind=="uia_action"})));
                }
                match receiver.recv_timeout(Duration::from_millis(5)) {
                    Ok(Ok(raw)) => break raw,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    _ => {
                        return Err(failure(
                            "Se interrumpió el canal del host de accesibilidad.",
                        ));
                    }
                }
            };
            drop(wait);
            indicator::check()?;
            let _decode = operation::span("worker.decode_json");
            let answer: Value = serde_json::from_slice(&raw)
                .map_err(|_| failure("La respuesta del host UIA no es válida."))?;
            if answer["id"] != self.request || answer["ok"].as_bool().is_none() {
                return Err(failure(
                    "La respuesta del host UIA no coincide con la petición.",
                ));
            }
            Ok((answer, raw.len()))
        })();
        let (mut answer, wire_bytes) = match result {
            Ok(answer) => answer,
            Err(error) => {
                self.healthy = false;
                let mut value = error.value();
                if submitted && kind == "uia_action" {
                    value["context"]["action_may_have_completed"] = json!(true);
                    value["context"]["automatic_retry"] = json!(false);
                    value["retriable"] = json!(false);
                }
                return Err(Error::from_value(&value));
            }
        };
        for (key, label) in [
            ("com_init_ms", "worker.uia_com_init"),
            ("elapsed_ms", "worker.uia_host_execute"),
        ] {
            if let Some(ms) = answer["host"][key].as_f64() {
                operation::record(label, ms);
            }
        }
        if answer["host"]["registry_hit"] == true {
            operation::record("worker.uia_registry_hit", 0.0);
        }
        if let Some(reads) = answer["host"]["lookup_reads"].as_u64() {
            operation::count("worker.uia_tree_lookup", 1);
            operation::count("worker.uia_tree_lookup_value_nodes", reads);
        }
        if answer["ok"] != true {
            if kind == "accessibility" {
                self.tree.reset();
            }
            if answer["error"]["code"] == "UIA_FAILED" {
                self.healthy = false;
            }
            return Err(Error::from_value(&answer["error"]));
        }
        let mut value = answer["result"].take();
        if kind == "accessibility" {
            if let Some(key) = uia_tree::key(&data).filter(|_| uia_tree::enabled()) {
                let patch = value.get("tree_delta").is_some();
                let _decode = operation::span("worker.uia_tree_apply");
                let Some(changed) = self.tree.decode(key, self.request, &mut value) else {
                    self.healthy = false;
                    return Err(failure(
                        "La actualización incremental UIA no coincide con el árbol base.",
                    ));
                };
                operation::count(
                    if patch {
                        "worker.uia_tree_delta"
                    } else {
                        "worker.uia_tree_full"
                    },
                    1,
                );
                operation::count("worker.uia_tree_changed_nodes", changed as u64);
                operation::count(
                    "worker.uia_tree_nodes",
                    value["elements"].as_array().unwrap().len() as u64,
                );
            } else {
                self.tree.reset();
            }
            operation::count("worker.uia_tree_wire_bytes", wire_bytes as u64);
        }
        Ok(value)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.sender.take();
        // A provider can hang in COM indefinitely; closing stdin alone is not
        // enough to release a busy host. Terminating it also unblocks pipe I/O.
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(thread) = self.io_thread.take() {
            let _ = thread.join();
        }
    }
}
fn failure(message: &str) -> Error {
    Error::new("UIA_HOST_FAILED", message).context(json!({"automatic_retry":false}))
}

/// A parent process handle also covers abnormal parent termination while a
/// provider is hung. No persistent Windows service or orphan remains.
fn watch_parent(pid: u32) -> Result<()> {
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };
    let parent = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }
        .map_err(|_| failure("No se pudo vigilar el proceso propietario del host."))?;
    let raw = parent.0 as usize;
    if thread::Builder::new()
        .name("omnidesktop-uia-owner".into())
        .spawn(move || unsafe {
            let handle = windows::Win32::Foundation::HANDLE(raw as *mut _);
            let _ = WaitForSingleObject(handle, INFINITE);
            let _ = CloseHandle(handle);
            std::process::exit(0);
        })
        .is_err()
    {
        let _ = unsafe { CloseHandle(parent) };
        return Err(failure("No se pudo iniciar el vigilante del host."));
    }
    Ok(())
}

pub(crate) fn run(parent: u32, cookie: usize) -> Result<()> {
    watch_parent(parent)?;
    user_input::inherit_cookie(cookie);
    let mut reader = BufReader::new(io::stdin().lock());
    let mut output = io::stdout().lock();
    // Delay COM startup until the first request: even a COM activation
    // timeout is bounded by the parent's worker deadline.
    let mut context = None;
    let mut tree = uia_tree::Tree::default();
    while let Some(raw) =
        read_frame(&mut reader, REQUEST_LIMIT).map_err(|_| failure("Trama UIA inválida."))?
    {
        let request: Value =
            serde_json::from_slice(&raw).map_err(|_| failure("JSON UIA inválido."))?;
        let id = request["id"]
            .as_u64()
            .ok_or_else(|| failure("Falta el identificador UIA."))?;
        let mut init_ms = None;
        let mut host = json!({});
        let result = (|| {
            if context.is_none() {
                let start = Instant::now();
                context = Some(accessibility::Context::new()?);
                init_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
            }
            let start = Instant::now();
            let context = context.as_mut().unwrap();
            let result = context.dispatch(request["kind"].as_str().unwrap_or(""), &request["data"]);
            host["elapsed_ms"] = json!(start.elapsed().as_secs_f64() * 1000.0);
            host["registry_hit"] = json!(context.registry_hit());
            if let Some(reads) = context.lookup_reads() {
                host["lookup_reads"] = json!(reads);
            }
            result
        })();
        if let Some(ms) = init_ms {
            host["com_init_ms"] = json!(ms);
        }
        let result = if request["kind"] == "accessibility" {
            match result {
                Ok(mut result) => {
                    if let Some(key) =
                        uia_tree::key(&request["data"]).filter(|_| uia_tree::enabled())
                    {
                        tree.encode(key, id, &mut result);
                    } else {
                        tree.reset();
                    }
                    Ok(result)
                }
                Err(error) => {
                    tree.reset();
                    Err(error)
                }
            }
        } else {
            result
        };
        let answer = match result {
            Ok(result) => json!({"id":id,"ok":true,"result":result,"host":host}),
            Err(error) => json!({"id":id,"ok":false,"error":error.value(),"host":host}),
        };
        let raw = serde_json::to_vec(&answer)
            .map_err(|_| failure("No se pudo serializar la respuesta UIA."))?;
        if raw.len() + 1 > RESPONSE_LIMIT {
            return Err(failure("La respuesta UIA excede el límite."));
        }
        if output
            .write_all(&raw)
            .and_then(|_| output.write_all(b"\n"))
            .and_then(|_| output.flush())
            .is_err()
        {
            break;
        }
        if context.is_none() {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_frames_do_not_consume_the_next_message() {
        let mut reader = BufReader::new(&b"{}\n[]\n"[..]);
        assert_eq!(read_frame(&mut reader, 4).unwrap().unwrap(), b"{}\n");
        assert_eq!(read_frame(&mut reader, 4).unwrap().unwrap(), b"[]\n");
        assert!(read_frame(&mut reader, 4).unwrap().is_none());
        assert!(read_frame(&mut BufReader::new(&b"123456\n"[..]), 4).is_err());
        assert!(read_frame(&mut BufReader::new(&b"unfinished"[..]), 32).is_err());
    }
}
