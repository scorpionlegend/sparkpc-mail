//! Integration tests for IMAP synchronization against a scripted local
//! IMAP server on loopback.
//!
//! The real `imap` client and the real `sync_folder` parser run against a
//! tiny in-test server that speaks enough IMAP (greeting, LOGIN, SELECT,
//! UID SEARCH, UID FETCH with a literal, LOGOUT) to exercise the full path
//! without TLS: the test constructs the client from a plain `TcpStream`
//! directly, which is exactly the transport-agnostic boundary `sync_folder`
//! is written against.

use super::sync_folder;
use crate::accounts::{Account, Provider};
use crate::database::Database;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

const RAW_MESSAGE: &str = concat!(
    "From: Alice Example <alice@example.com>\r\n",
    "To: me@example.com\r\n",
    "Subject: Hello from the local server\r\n",
    "Date: Fri, 18 Dec 2026 10:00:00 +0000\r\n",
    "MIME-Version: 1.0\r\n",
    "Content-Type: text/plain; charset=utf-8\r\n",
    "\r\n",
    "Integration test body.\r\n",
);

struct LocalImapServer {
    addr: SocketAddr,
    commands: Arc<Mutex<Vec<String>>>,
    handle: Option<JoinHandle<()>>,
}

impl LocalImapServer {
    fn start(uid_validity: u32, uids: Vec<u32>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        let commands = Arc::new(Mutex::new(Vec::new()));
        let recorded = commands.clone();
        let messages: Vec<(u32, Vec<u8>)> = uids
            .iter()
            .map(|uid| (*uid, RAW_MESSAGE.as_bytes().to_vec()))
            .collect();

        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept connection");
            serve(stream, uid_validity, &uids, &messages, &recorded);
        });

        Self {
            addr,
            commands,
            handle: Some(handle),
        }
    }

    fn session(&self) -> imap::Session<TcpStream> {
        let stream = TcpStream::connect(self.addr).expect("connect to test server");
        let mut client = imap::Client::new(stream);
        client.read_greeting().expect("IMAP greeting");
        client
            .login("me@example.com", "secret")
            .expect("test server login")
    }

    fn commands(&self) -> Vec<String> {
        self.commands.lock().unwrap().clone()
    }
}

impl Drop for LocalImapServer {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn serve(
    mut stream: TcpStream,
    uid_validity: u32,
    uids: &[u32],
    messages: &[(u32, Vec<u8>)],
    commands: &Mutex<Vec<String>>,
) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    write_text(&mut stream, "* OK [CAPABILITY IMAP4rev1 IDLE] SparkPC test server\r\n");

    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let command = line.trim_end().to_string();
        commands.lock().unwrap().push(command.clone());

        let mut parts = command.splitn(3, ' ');
        let tag = parts.next().unwrap_or("*").to_string();
        let verb = parts.next().unwrap_or("").to_uppercase();
        let rest = parts.next().unwrap_or("");

        match verb.as_str() {
            "CAPABILITY" => write_text(
                &mut stream,
                &format!("* CAPABILITY IMAP4rev1 IDLE\r\n{tag} OK CAPABILITY completed\r\n"),
            ),
            "LOGIN" => write_text(&mut stream, &format!("{tag} OK LOGIN completed\r\n")),
            "SELECT" | "EXAMINE" => {
                let mut response = format!(
                    "* {} EXISTS\r\n* 0 RECENT\r\n* OK [UIDVALIDITY {uid_validity}] UIDs valid\r\n",
                    uids.len()
                );
                response.push_str(&format!(
                    "* OK [UIDNEXT 999] Predicted next UID\r\n{tag} OK [READ-WRITE] SELECT completed\r\n"
                ));
                write_text(&mut stream, &response);
            }
            "UID" => {
                let mut sub = rest.splitn(2, ' ');
                let subverb = sub.next().unwrap_or("").to_uppercase();
                let args = sub.next().unwrap_or("");
                match subverb.as_str() {
                    "SEARCH" => {
                        let list = uids
                            .iter()
                            .map(|uid| uid.to_string())
                            .collect::<Vec<_>>()
                            .join(" ");
                        write_text(
                            &mut stream,
                            &format!("* SEARCH {list}\r\n{tag} OK UID SEARCH completed\r\n"),
                        );
                    }
                    "FETCH" => {
                        let mut fetch = args.splitn(2, ' ');
                        let set = fetch.next().unwrap_or("");
                        let query = fetch.next().unwrap_or("");
                        for uid in parse_uid_set(set, uids) {
                            let sequence = uids
                                .iter()
                                .position(|candidate| *candidate == uid)
                                .map(|index| index + 1)
                                .unwrap_or(1);
                            if query.contains("BODY.PEEK") {
                                let raw = messages
                                    .iter()
                                    .find(|(candidate, _)| *candidate == uid)
                                    .map(|(_, raw)| raw.clone())
                                    .unwrap_or_default();
                                write_text(
                                    &mut stream,
                                    &format!(
                                        "* {sequence} FETCH (UID {uid} FLAGS (\\Seen) RFC822.SIZE {} BODY[] {{{}}}\r\n",
                                        raw.len(),
                                        raw.len()
                                    ),
                                );
                                stream.write_all(&raw).unwrap();
                                write_text(&mut stream, ")\r\n");
                            } else {
                                write_text(
                                    &mut stream,
                                    &format!(
                                        "* {sequence} FETCH (UID {uid} FLAGS (\\Seen))\r\n"
                                    ),
                                );
                            }
                        }
                        write_text(&mut stream, &format!("{tag} OK UID FETCH completed\r\n"));
                    }
                    _ => write_text(&mut stream, &format!("{tag} BAD unsupported\r\n")),
                }
            }
            "LOGOUT" => {
                write_text(
                    &mut stream,
                    &format!("* BYE logging out\r\n{tag} OK LOGOUT completed\r\n"),
                );
                break;
            }
            _ => write_text(&mut stream, &format!("{tag} BAD unsupported\r\n")),
        }
    }
}

fn write_text(stream: &mut TcpStream, text: &str) {
    let _ = stream.write_all(text.as_bytes());
    let _ = stream.flush();
}

fn parse_uid_set(set: &str, available: &[u32]) -> Vec<u32> {
    let mut out = Vec::new();
    for part in set.split(',') {
        if part == "1:*" || part == "*" {
            out.extend_from_slice(available);
        } else if let Ok(uid) = part.parse::<u32>() {
            out.push(uid);
        }
    }
    out
}

fn test_account() -> Account {
    Account::new("me@example.com", "Me", Provider::Imap)
}

#[test]
fn syncs_a_message_from_a_local_imap_server() {
    let server = LocalImapServer::start(777, vec![42]);
    let mut session = server.session();

    let db = Database::open_in_memory().unwrap();
    let account_id = db.save_account(&test_account()).unwrap();
    let inbox = db.upsert_folder(account_id, "INBOX", "Inbox", "inbox").unwrap();

    let inserted = sync_folder(&db, &mut session, inbox, "INBOX").unwrap();
    assert_eq!(inserted, 1);

    let messages = db.messages(inbox).unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].subject, "Hello from the local server");
    assert_eq!(messages[0].sender, "Alice Example");
    assert!(messages[0].seen, "the server reported \\Seen");

    let full = db.message(messages[0].id).unwrap().unwrap();
    assert!(full.body_text.contains("Integration test body."));

    assert_eq!(db.sync_state(inbox).unwrap(), Some((Some(777), Some(42))));

    // The client must use BODY.PEEK[] so syncing never marks mail read.
    assert!(server
        .commands()
        .iter()
        .any(|command| command.contains("BODY.PEEK[]")));

    drop(session);
}

#[test]
fn uidvalidity_change_resets_the_folder_cache() {
    let server = LocalImapServer::start(777, vec![42]);
    let mut session = server.session();

    let db = Database::open_in_memory().unwrap();
    let account_id = db.save_account(&test_account()).unwrap();
    let inbox = db.upsert_folder(account_id, "INBOX", "Inbox", "inbox").unwrap();

    // Cached state from an older UIDVALIDITY with a stale message.
    db.set_sync_state(inbox, Some(1), Some(5)).unwrap();
    let mut stale = crate::database::StoredMessage {
        uid: Some(5),
        subject: "Stale".into(),
        ..Default::default()
    };
    stale.folder_id = inbox;
    db.insert_message(inbox, &stale).unwrap();

    let inserted = sync_folder(&db, &mut session, inbox, "INBOX").unwrap();
    assert_eq!(inserted, 1);

    let messages = db.messages(inbox).unwrap();
    assert_eq!(messages.len(), 1, "the stale message was discarded");
    assert_eq!(messages[0].subject, "Hello from the local server");
    assert_eq!(db.sync_state(inbox).unwrap(), Some((Some(777), Some(42))));

    drop(session);
}

#[test]
fn incremental_sync_only_fetches_new_uids() {
    let server = LocalImapServer::start(777, vec![42]);
    let mut session = server.session();

    let db = Database::open_in_memory().unwrap();
    let account_id = db.save_account(&test_account()).unwrap();
    let inbox = db.upsert_folder(account_id, "INBOX", "Inbox", "inbox").unwrap();

    // Everything up to UID 42 is already cached.
    db.set_sync_state(inbox, Some(777), Some(42)).unwrap();
    let inserted = sync_folder(&db, &mut session, inbox, "INBOX").unwrap();
    assert_eq!(inserted, 0);
    assert!(db.messages(inbox).unwrap().is_empty());
    assert!(!server
        .commands()
        .iter()
        .any(|command| command.contains("BODY.PEEK[]")));

    drop(session);
}
