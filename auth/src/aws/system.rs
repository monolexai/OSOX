use super::{
    AwsCredentialError, AwsCredentialIo, AwsHttpRequest, AwsHttpResponse, AwsProcessOutput,
    AwsProcessRequest,
};
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
#[cfg(any(target_os = "macos", windows))]
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct SystemAwsCredentialIo;

impl AwsCredentialIo for SystemAwsCredentialIo {
    fn env(&self, name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|value| !value.is_empty())
    }

    fn read_file(
        &self,
        path: &Path,
        max_bytes: usize,
    ) -> Result<Option<Vec<u8>>, AwsCredentialError> {
        let mut file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(AwsCredentialError::io("unable to read AWS credential file")),
        };
        if file
            .metadata()
            .ok()
            .is_some_and(|metadata| metadata.len() > max_bytes as u64)
        {
            return Err(AwsCredentialError::limited(
                "AWS credential file is too large",
            ));
        }
        let mut bytes = Vec::with_capacity(max_bytes.min(8192));
        file.by_ref()
            .take(max_bytes.saturating_add(1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| AwsCredentialError::io("unable to read AWS credential file"))?;
        if bytes.len() > max_bytes {
            return Err(AwsCredentialError::limited(
                "AWS credential file is too large",
            ));
        }
        Ok(Some(bytes))
    }

    fn http(&self, request: &AwsHttpRequest) -> Result<AwsHttpResponse, AwsCredentialError> {
        let builder = ureq::AgentBuilder::new()
            .redirects(0)
            .try_proxy_from_env(request.use_environment_proxy)
            .timeout_connect(request.timeout.min(Duration::from_secs(3)))
            .timeout_read(request.timeout)
            .timeout_write(request.timeout)
            .timeout(request.timeout);
        #[cfg(any(target_os = "macos", windows))]
        let builder = builder.tls_connector(Arc::new(
            ureq::native_tls::TlsConnector::new()
                .map_err(|_| AwsCredentialError::http("AWS TLS setup failed"))?,
        ));
        let agent = builder.build();
        let mut outgoing = agent.request(request.method.as_str(), &request.uri);
        for (name, value) in &request.headers {
            outgoing = outgoing.set(name, value.expose());
        }
        let response = match request.body.as_ref() {
            Some(body) => outgoing.send_string(body.expose()),
            None => outgoing.call(),
        };
        let response = match response {
            Ok(response) => response,
            Err(ureq::Error::Status(_, response)) => response,
            Err(_) => return Err(AwsCredentialError::http("AWS credential request failed")),
        };
        let status = response.status();
        let mut body = Vec::with_capacity(request.max_response_bytes.min(8192));
        response
            .into_reader()
            .take(request.max_response_bytes.saturating_add(1) as u64)
            .read_to_end(&mut body)
            .map_err(|_| AwsCredentialError::http("AWS credential response read failed"))?;
        if body.len() > request.max_response_bytes {
            return Err(AwsCredentialError::limited(
                "AWS credential response is too large",
            ));
        }
        Ok(AwsHttpResponse { status, body })
    }

    fn run_process(
        &self,
        request: &AwsProcessRequest,
    ) -> Result<AwsProcessOutput, AwsCredentialError> {
        let mut child = Command::new(&request.program)
            .args(&request.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| AwsCredentialError::process("AWS credential process failed to start"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or(AwsCredentialError::process("AWS credential process has no stdout"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or(AwsCredentialError::process("AWS credential process has no stderr"))?;
        let max_output_bytes = request.max_output_bytes;
        let (output_tx, output_rx) = mpsc::channel();
        let stdout_tx = output_tx.clone();
        let _stdout_reader = thread::spawn(move || {
            let _ = stdout_tx.send((true, read_capped(stdout, max_output_bytes)));
        });
        let _stderr_reader = thread::spawn(move || {
            let _ = output_tx.send((false, read_capped(stderr, max_output_bytes)));
        });
        let deadline = Instant::now() + request.timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(AwsCredentialError::process(
                        "AWS credential process timed out",
                    ));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(AwsCredentialError::process(
                        "AWS credential process wait failed",
                    ));
                }
            }
        };
        let mut stdout = None;
        let mut truncated = false;
        let mut retained_bytes = 0_usize;
        for _ in 0..2 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let (is_stdout, output) = output_rx.recv_timeout(remaining).map_err(|_| {
                AwsCredentialError::process("AWS credential process output timed out")
            })?;
            let (output, output_truncated) = output?;
            truncated |= output_truncated;
            retained_bytes = retained_bytes.saturating_add(output.len());
            if is_stdout {
                stdout = Some(output);
            }
        }
        truncated |= retained_bytes > request.max_output_bytes;
        Ok(AwsProcessOutput {
            exit_code: status.code(),
            stdout: stdout.ok_or(AwsCredentialError::process(
                "AWS credential process has no stdout",
            ))?,
            truncated,
        })
    }

    fn now_unix_seconds(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0)
    }
}

fn read_capped(
    mut reader: impl Read,
    max_bytes: usize,
) -> Result<(Vec<u8>, bool), AwsCredentialError> {
    let mut kept = Vec::with_capacity(max_bytes.min(8192));
    let mut buffer = [0_u8; 8192];
    let mut truncated = false;
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|_| AwsCredentialError::process("AWS credential process output failed"))?;
        if read == 0 {
            break;
        }
        let remaining = max_bytes.saturating_sub(kept.len());
        let take = remaining.min(read);
        kept.extend_from_slice(&buffer[..take]);
        truncated |= take < read;
    }
    Ok((kept, truncated))
}
