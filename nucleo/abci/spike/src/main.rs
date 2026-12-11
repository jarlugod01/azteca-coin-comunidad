use azteca_abci_spike::{wire, AztecaApp};
use azteca_coin::ChainConfig;
use std::{
    env, fs,
    io::{self, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MAX_CONNECTIONS: usize = 8;
const ABCI_IO_TIMEOUT: Duration = Duration::from_secs(30);
static NEXT_CONNECTION_ID: AtomicU64 = AtomicU64::new(1);

struct ConnectionGuard(Arc<AtomicUsize>);
impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

fn read_until(stream: &mut TcpStream, mut output: &mut [u8], deadline: Instant) -> io::Result<()> {
    while !output.is_empty() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "ABCI read deadline elapsed",
            ));
        }
        stream.set_read_timeout(Some(remaining))?;
        match stream.read(output) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
            Ok(count) => output = &mut output[count..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            // Unix reports socket read timeouts as WouldBlock; preserve the same timeout semantics as Windows.
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "ABCI read deadline elapsed",
                ));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

trait DeadlineWrite: Write {
    fn set_write_timeout(&self, timeout: Duration) -> io::Result<()>;
}

impl DeadlineWrite for TcpStream {
    fn set_write_timeout(&self, timeout: Duration) -> io::Result<()> {
        TcpStream::set_write_timeout(self, Some(timeout))
    }
}

fn write_until<W: DeadlineWrite>(
    stream: &mut W,
    mut input: &[u8],
    deadline: Instant,
) -> io::Result<()> {
    while !input.is_empty() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "ABCI write deadline elapsed",
            ));
        }
        stream.set_write_timeout(remaining)?;
        match stream.write(input) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
            Ok(count) => input = &input[count..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    stream.flush()
}

#[derive(Debug, PartialEq, Eq)]
enum FrameRead {
    Frame(Vec<u8>),
    PeerClosed,
    Idle,
}

fn read_frame(stream: &mut TcpStream, timeout: Duration) -> io::Result<FrameRead> {
    let mut deadline = Instant::now() + timeout;
    let mut length = 0usize;
    let mut shift = 0u32;
    let mut prefix_bytes = 0usize;
    loop {
        let mut byte = [0u8; 1];
        match read_until(stream, &mut byte, deadline) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof && prefix_bytes == 0 => {
                return Ok(FrameRead::PeerClosed)
            }
            // ABCI clients keep their connections open between requests. A timeout before
            // the first frame byte means idle, not that the peer has disconnected.
            Err(error) if error.kind() == io::ErrorKind::TimedOut && prefix_bytes == 0 => {
                return Ok(FrameRead::Idle)
            }
            Err(error) => return Err(error),
        }
        // Start the frame budget when its first byte arrives, after any idle time.
        if prefix_bytes == 0 {
            deadline = Instant::now() + timeout;
        }
        prefix_bytes += 1;
        if shift >= usize::BITS || (shift == usize::BITS - 1 && byte[0] > 1) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid protobuf frame length",
            ));
        }
        length |= usize::from(byte[0] & 0x7f) << shift;
        if byte[0] & 0x80 == 0 {
            break;
        }
        shift += 7;
        if shift >= 70 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid protobuf frame length",
            ));
        }
    }
    if length > wire::MAX_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "ABCI frame exceeds 32 MiB",
        ));
    }
    let mut frame = vec![0u8; length];
    read_until(stream, &mut frame, deadline)?;
    Ok(FrameRead::Frame(frame))
}

fn request_label(request: &wire::Request) -> String {
    match request {
        wire::Request::Echo(_) => "Echo".to_string(),
        wire::Request::Flush => "Flush".to_string(),
        wire::Request::Info => "Info".to_string(),
        wire::Request::InitChain { .. } => "InitChain".to_string(),
        wire::Request::Query { .. } => "Query".to_string(),
        wire::Request::CheckTx(_) => "CheckTx".to_string(),
        wire::Request::Commit => "Commit".to_string(),
        wire::Request::ListSnapshots => "ListSnapshots".to_string(),
        wire::Request::OfferSnapshot => "OfferSnapshot".to_string(),
        wire::Request::LoadSnapshotChunk => "LoadSnapshotChunk".to_string(),
        wire::Request::ApplySnapshotChunk => "ApplySnapshotChunk".to_string(),
        wire::Request::PrepareProposal { .. } => "PrepareProposal".to_string(),
        wire::Request::ProcessProposal { height, .. } => {
            format!("ProcessProposal@height={height}")
        }
        wire::Request::ExtendVote => "ExtendVote".to_string(),
        wire::Request::VerifyVoteExtension { .. } => "VerifyVoteExtension".to_string(),
        wire::Request::FinalizeBlock { height, .. } => format!("FinalizeBlock@height={height}"),
        wire::Request::InsertTx(_) => "InsertTx".to_string(),
        wire::Request::ReapTxs(_) => "ReapTxs".to_string(),
    }
}

fn log_connection_close(
    connection_id: u64,
    peer: SocketAddr,
    local: SocketAddr,
    stage: &str,
    reason: &str,
    last_method: &str,
    error: Option<&io::Error>,
) {
    let unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    match error {
        Some(error) => eprintln!(
            "ABCI_CONNECTION_CLOSED unix_ms={unix_ms} pid={} connection_id={connection_id} peer={peer} local={local} stage={stage} reason={reason} error_kind={:?} error={error:?} last_method={last_method}",
            std::process::id(),
            error.kind(),
        ),
        None => eprintln!(
            "ABCI_CONNECTION_CLOSED unix_ms={unix_ms} pid={} connection_id={connection_id} peer={peer} local={local} stage={stage} reason={reason} last_method={last_method}",
            std::process::id(),
        ),
    }
}

fn serve_connection(
    mut stream: TcpStream,
    app: Arc<Mutex<AztecaApp>>,
    data_dir: PathBuf,
    io_timeout: Duration,
) {
    let connection_id = NEXT_CONNECTION_ID.fetch_add(1, Ordering::Relaxed);
    let peer = stream
        .peer_addr()
        .unwrap_or_else(|_| SocketAddr::from(([0, 0, 0, 0], 0)));
    let local = stream
        .local_addr()
        .unwrap_or_else(|_| SocketAddr::from(([0, 0, 0, 0], 0)));
    let mut last_method = "none".to_string();
    loop {
        let request = match read_frame(&mut stream, io_timeout) {
            Ok(FrameRead::Frame(frame)) => frame,
            Ok(FrameRead::Idle) => continue,
            Ok(FrameRead::PeerClosed) => {
                log_connection_close(
                    connection_id,
                    peer,
                    local,
                    "read_frame",
                    "peer_eof",
                    &last_method,
                    None,
                );
                return;
            }
            Err(error) => {
                log_connection_close(
                    connection_id,
                    peer,
                    local,
                    "read_frame",
                    "read_error",
                    &last_method,
                    Some(&error),
                );
                return;
            }
        };
        let parsed = match wire::decode_request(&request) {
            Ok(parsed) => {
                last_method = request_label(&parsed);
                parsed
            }
            Err(error) => {
                let message = io::Error::new(io::ErrorKind::InvalidData, error.to_string());
                log_connection_close(
                    connection_id,
                    peer,
                    local,
                    "decode_request",
                    "invalid_abci_request",
                    &last_method,
                    Some(&message),
                );
                return;
            }
        };
        let response = match app.lock() {
            Ok(mut application) => wire::dispatch(&mut application, parsed, &data_dir),
            Err(_) => {
                let message = io::Error::other("application state mutex poisoned");
                log_connection_close(
                    connection_id,
                    peer,
                    local,
                    "dispatch",
                    "application_lock_poisoned",
                    &last_method,
                    Some(&message),
                );
                return;
            }
        };
        let framed = match wire::encode_delimited(&response) {
            Ok(framed) => framed,
            Err(error) => {
                let message = io::Error::new(io::ErrorKind::InvalidData, error.to_string());
                log_connection_close(
                    connection_id,
                    peer,
                    local,
                    "encode_response",
                    "invalid_abci_response",
                    &last_method,
                    Some(&message),
                );
                return;
            }
        };
        if let Err(error) = write_until(&mut stream, &framed, Instant::now() + io_timeout) {
            log_connection_close(
                connection_id,
                peer,
                local,
                "write_response",
                "write_error",
                &last_method,
                Some(&error),
            );
            return;
        }
    }
}

fn run() -> Result<(), String> {
    let config_path = env::var_os("AZT_ABCI_CONFIG")
        .map(PathBuf::from)
        .ok_or_else(|| "AZT_ABCI_CONFIG must point to an isolated ChainConfig JSON".to_string())?;
    let data_dir = env::var_os("AZT_ABCI_DATA_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| "AZT_ABCI_DATA_DIR must be unique for this app process".to_string())?;
    let config: ChainConfig = serde_json::from_slice(
        &fs::read(&config_path).map_err(|error| format!("cannot read app config: {error}"))?,
    )
    .map_err(|error| format!("invalid app config: {error}"))?;
    let app = AztecaApp::load(config, &data_dir)
        .map_err(|error| format!("cannot recover app: {error}"))?;
    let chain_id = app.chain_id().to_owned();
    let bind: SocketAddr = env::var("AZT_ABCI_BIND")
        .unwrap_or_else(|_| "127.0.0.1:26658".to_string())
        .parse()
        .map_err(|_| "AZT_ABCI_BIND must be a loopback socket address".to_string())?;
    if !bind.ip().is_loopback() {
        return Err("ABCI socket must bind to loopback".into());
    }
    let listener =
        TcpListener::bind(bind).map_err(|error| format!("cannot bind ABCI socket: {error}"))?;
    let shared_app = Arc::new(Mutex::new(app));
    let connections = Arc::new(AtomicUsize::new(0));
    println!("AZT ABCI v0.40 socket ready at {bind} for chain {chain_id}");
    for incoming in listener.incoming() {
        let Ok(stream) = incoming else { continue };
        if connections.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
            connections.fetch_sub(1, Ordering::Release);
            drop(stream);
            continue;
        }
        let guard = ConnectionGuard(connections.clone());
        let application = shared_app.clone();
        let dir = data_dir.clone();
        thread::spawn(move || {
            let _guard = guard;
            serve_connection(stream, application, dir, ABCI_IO_TIMEOUT);
        });
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("ABCI adapter stopped: {error}");
        std::process::exit(2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use azteca_coin::ChainConfig;
    use ed25519_dalek::SigningKey;
    use std::collections::{BTreeMap, BTreeSet};
    use std::net::TcpListener;

    fn connected_pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let client = TcpStream::connect(address).unwrap();
        let (server, _) = listener.accept().unwrap();
        (server, client)
    }

    #[test]
    fn partial_frame_has_a_total_read_deadline() {
        let (mut server, mut client) = connected_pair();
        client.write_all(&[0x80]).unwrap();
        let result = read_frame(&mut server, Duration::from_millis(100));
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn idle_time_before_first_byte_does_not_consume_frame_budget() {
        let (mut server, mut client) = connected_pair();
        let sender = thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            client.write_all(&[1]).unwrap();
            thread::sleep(Duration::from_millis(300));
            client.write_all(&[42]).unwrap();
        });
        assert_eq!(read_frame(&mut server, Duration::from_millis(500)).unwrap(), FrameRead::Frame(vec![42]));
        sender.join().unwrap();
    }

    #[test]
    fn idle_connection_can_receive_a_frame_after_idle_timeout() {
        let (mut server, mut client) = connected_pair();
        assert_eq!(
            read_frame(&mut server, Duration::from_millis(50)).unwrap(),
            FrameRead::Idle
        );

        let echo_request = [0x0a, 0x03, 0x0a, 0x01, b'x'];
        client.write_all(&[echo_request.len() as u8]).unwrap();
        client.write_all(&echo_request).unwrap();
        assert_eq!(
            read_frame(&mut server, Duration::from_secs(1)).unwrap(),
            FrameRead::Frame(echo_request.to_vec())
        );
    }

    #[test]
    fn orderly_peer_close_is_distinguished_from_idle() {
        let (mut server, client) = connected_pair();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        assert_eq!(
            read_frame(&mut server, Duration::from_secs(1)).unwrap(),
            FrameRead::PeerClosed
        );
    }

    #[test]
    fn unread_peer_hits_write_deadline() {
        struct SlowWriter;
        impl Write for SlowWriter {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                thread::sleep(Duration::from_millis(120));
                Ok(bytes.len().min(1))
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        impl DeadlineWrite for SlowWriter {
            fn set_write_timeout(&self, _timeout: Duration) -> io::Result<()> {
                Ok(())
            }
        }

        let mut server = SlowWriter;
        let result = write_until(
            &mut server,
            &[0x5a, 0x5a],
            Instant::now() + Duration::from_millis(100),
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn request_labels_never_include_transaction_payloads() {
        let request = wire::Request::CheckTx(b"private-payload-marker".to_vec());
        assert_eq!(request_label(&request), "CheckTx");
        assert!(!request_label(&request).contains("private-payload-marker"));
    }

    #[test]
    fn block_method_labels_include_height_without_transaction_bytes() {
        let request = wire::Request::FinalizeBlock {
            votes: vec![],
            height: 27,
            txs: vec![b"private-payload-marker".to_vec()],
        };
        assert_eq!(request_label(&request), "FinalizeBlock@height=27");
        assert!(!request_label(&request).contains("private-payload-marker"));
    }

    #[test]
    fn oversized_process_proposal_is_rejected_and_socket_stays_usable() {
        fn varint(mut value: usize, output: &mut Vec<u8>) {
            while value >= 0x80 {
                output.push((value as u8) | 0x80);
                value >>= 7;
            }
            output.push(value as u8);
        }
        fn bytes_field(tag: usize, bytes: &[u8], output: &mut Vec<u8>) {
            varint((tag << 3) | 2, output);
            varint(bytes.len(), output);
            output.extend_from_slice(bytes);
        }

        let owner = SigningKey::from_bytes(&[41; 32]);
        let validator = SigningKey::from_bytes(&[42; 32]);
        let address = |key: &SigningKey| hex::encode(key.verifying_key().as_bytes());
        let config = ChainConfig::for_chain(
            "wire-limit-test",
            [address(&validator)].into_iter().collect::<BTreeSet<_>>(),
            Some(500),
            [(address(&owner), 400)]
                .into_iter()
                .collect::<BTreeMap<_, _>>(),
            1,
        );
        let app = AztecaApp::new(config).unwrap();
        let (server, mut client) = connected_pair();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let server_thread = thread::spawn(move || {
            serve_connection(
                server,
                Arc::new(Mutex::new(app)),
                PathBuf::new(),
                Duration::from_secs(2),
            );
        });

        let mut proposal = Vec::new();
        for _ in 0..100_000 {
            bytes_field(1, &[], &mut proposal);
        }
        let mut request = Vec::new();
        bytes_field(17, &proposal, &mut request);
        client
            .write_all(&wire::encode_delimited(&request).unwrap())
            .unwrap();
        assert_eq!(
            read_frame(&mut client, Duration::from_secs(2)).unwrap(),
            FrameRead::Frame(vec![0x92, 0x01, 0x02, 0x08, 0x02])
        );

        client
            .write_all(&wire::encode_delimited(&[0x1a, 0x00]).unwrap())
            .unwrap();
        let FrameRead::Frame(info_response) =
            read_frame(&mut client, Duration::from_secs(2)).unwrap()
        else {
            panic!("ABCI socket closed after rejecting the oversized proposal");
        };
        assert_eq!(info_response.first(), Some(&0x22));
        drop(client);
        server_thread.join().unwrap();
    }
}
