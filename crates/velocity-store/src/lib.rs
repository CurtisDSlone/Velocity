//! Immutable content-addressed objects and atomic mutable refs for Velocity.
// file-kw: blob storage cas database persistence sha256 git objects

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const FORMAT_VERSION: u8 = 1;
const MAX_OBJECT_BYTES: usize = 16 * 1024 * 1024;
static TEMP_NONCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum ObjectKind {
    Policy = 1,
    Manifest = 2,
    State = 3,
    Request = 4,
    Outcome = 5,
    Receipt = 6,
    TransitionCommit = 7,
    VerificationResult = 8,
    Checkpoint = 9,
    Component = 10,
    Port = 11,
    Binding = 12,
    Composition = 13,
    Fixture = 14,
    TestRegistration = 15,
    BuildProvenance = 16,
    IdempotencyIndex = 17,
    Trace = 18,
    TraceApproval = 19,
    SourceBlob = 20,
    SourceTree = 21,
    /// A person's acceptance of a changed composition or policy, on a monitor's history.
    CarryForward = 22,
}

impl ObjectKind {
    fn from_tag(tag: u8) -> Result<Self, StoreError> {
        match tag {
            1 => Ok(Self::Policy),
            2 => Ok(Self::Manifest),
            3 => Ok(Self::State),
            4 => Ok(Self::Request),
            5 => Ok(Self::Outcome),
            6 => Ok(Self::Receipt),
            7 => Ok(Self::TransitionCommit),
            8 => Ok(Self::VerificationResult),
            9 => Ok(Self::Checkpoint),
            10 => Ok(Self::Component),
            11 => Ok(Self::Port),
            12 => Ok(Self::Binding),
            13 => Ok(Self::Composition),
            14 => Ok(Self::Fixture),
            15 => Ok(Self::TestRegistration),
            16 => Ok(Self::BuildProvenance),
            17 => Ok(Self::IdempotencyIndex),
            18 => Ok(Self::Trace),
            19 => Ok(Self::TraceApproval),
            20 => Ok(Self::SourceBlob),
            21 => Ok(Self::SourceTree),
            22 => Ok(Self::CarryForward),
            _ => Err(StoreError::Corrupt("unknown object kind".into())),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Hash, Serialize)]
pub struct ObjectId(String);

impl ObjectId {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn from_hex(value: &str) -> Result<Self, StoreError> {
        Self::parse(value)
    }

    fn parse(value: &str) -> Result<Self, StoreError> {
        if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(StoreError::Corrupt("invalid object id".into()));
        }
        Ok(Self(value.to_ascii_lowercase()))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Object {
    pub kind: ObjectKind,
    pub payload: Vec<u8>,
}

impl Object {
    pub fn id(&self) -> ObjectId {
        ObjectId(hex(Sha256::digest(encode(self)).as_slice()))
    }
}

#[derive(Debug)]
pub enum StoreError {
    Io(std::io::Error),
    Corrupt(String),
    Conflict {
        expected: Option<ObjectId>,
        actual: Option<ObjectId>,
    },
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "store I/O: {error}"),
            Self::Corrupt(message) => write!(f, "store corruption: {message}"),
            Self::Conflict { expected, actual } => {
                write!(f, "ref conflict: expected {expected:?}, found {actual:?}")
            }
        }
    }
}

impl std::error::Error for StoreError {}

impl From<std::io::Error> for StoreError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

pub struct Store {
    root: PathBuf,
}

/// A hold on a store, until dropped. The system keeps it, and lets go when the process ends in
/// any way, so a killed writer leaves nothing that stops the next one.
///
/// Its holder can leave a note in it, which stays when the process ends before it is cleared,
/// so the next holder knows what this one was in the middle of.
pub struct Hold(File);

impl Hold {
    /// The note the last holder left, or `None` when it left nothing.
    pub fn noted(&mut self) -> Result<Option<Vec<u8>>, StoreError> {
        let mut note = Vec::new();
        self.0.seek(SeekFrom::Start(0))?;
        self.0.read_to_end(&mut note)?;
        Ok(Some(note).filter(|note| !note.is_empty()))
    }

    /// Leaves `note` in place of any there is. It outlives the process, and not a power cut:
    /// waiting for the disk here would be paid for by every holder.
    pub fn note(&mut self, note: &[u8]) -> Result<(), StoreError> {
        self.clear()?;
        self.0.seek(SeekFrom::Start(0))?;
        Ok(self.0.write_all(note)?)
    }

    pub fn clear(&mut self) -> Result<(), StoreError> {
        Ok(self.0.set_len(0)?)
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        // Closing the file would not do: a command another thread is starting shares it until
        // that command runs, and the hold would outlive this one by as long.
        let _ = self.0.unlock();
    }
}

/// One move of a ref: what it pointed at before, what it was given, and when (seconds since
/// the Unix epoch).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RefChange {
    pub previous: Option<ObjectId>,
    pub next: ObjectId,
    pub at: u64,
}

impl Store {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let root = root.into();
        fs::create_dir_all(root.join("objects"))?;
        fs::create_dir_all(root.join("refs"))?;
        Ok(Self { root })
    }

    // kw: write save blob
    pub fn put(&self, object: &Object) -> Result<ObjectId, StoreError> {
        let bytes = encode(object);
        if bytes.len() > MAX_OBJECT_BYTES {
            return Err(StoreError::Corrupt("object exceeds size limit".into()));
        }
        let id = ObjectId(hex(Sha256::digest(&bytes).as_slice()));
        let path = self.object_path(&id)?;
        if path.exists() {
            let held = self.get(&id)?;
            if held != *object {
                return Err(StoreError::Corrupt(
                    "object id collision or altered object".into(),
                ));
            }
            return Ok(id);
        }
        let parent = path.parent().expect("object path has parent");
        fs::create_dir_all(parent)?;
        let nonce = TEMP_NONCE.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(".tmp-{}-{nonce}", std::process::id()));
        {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        match fs::rename(&temporary, &path) {
            Ok(()) => Ok(id),
            Err(error) if path.exists() => {
                let _ = fs::remove_file(&temporary);
                let held = self.get(&id)?;
                if held == *object {
                    Ok(id)
                } else {
                    Err(StoreError::Io(error))
                }
            }
            Err(error) => {
                let _ = fs::remove_file(&temporary);
                Err(StoreError::Io(error))
            }
        }
    }

    // kw: read load blob
    pub fn get(&self, id: &ObjectId) -> Result<Object, StoreError> {
        let path = self.object_path(id)?;
        let mut bytes = Vec::new();
        File::open(path)?.read_to_end(&mut bytes)?;
        if bytes.len() > MAX_OBJECT_BYTES {
            return Err(StoreError::Corrupt("object exceeds size limit".into()));
        }
        let object = decode(&bytes)?;
        if object.id() != *id {
            return Err(StoreError::Corrupt("object digest mismatch".into()));
        }
        Ok(object)
    }

    pub fn read_ref(&self, name: &str) -> Result<Option<ObjectId>, StoreError> {
        let path = self.ref_path(name)?;
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(StoreError::Io(error)),
        };
        ObjectId::parse(text.trim()).map(Some)
    }

    pub fn refs(&self) -> Result<Vec<(String, ObjectId)>, StoreError> {
        let mut entries = Vec::new();
        self.collect_refs(&self.root.join("refs"), "", &mut entries)?;
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(entries)
    }

    pub fn verify_refs(&self) -> Result<(), StoreError> {
        for (_, id) in self.refs()? {
            self.get(&id)?;
        }
        Ok(())
    }

    // kw: cas optimistic concurrency atomic update conflict
    pub fn compare_and_swap_ref(
        &self,
        name: &str,
        expected: Option<&ObjectId>,
        next: &ObjectId,
    ) -> Result<(), StoreError> {
        self.get(next)?;
        let path = self.ref_path(name)?;
        let parent = path.parent().expect("ref path has parent");
        fs::create_dir_all(parent)?;
        let file = self.hold_file("refs")?;
        file.lock()?;
        let _hold = Hold(file);
        let actual = self.read_ref(name)?;
        if actual.as_ref() != expected {
            return Err(StoreError::Conflict {
                expected: expected.cloned(),
                actual,
            });
        }
        let temporary = parent.join(format!(".tmp-ref-{}", std::process::id()));
        {
            // Only the holder writes one, so a file that is there was left by a killed process
            // that had this process's ID.
            let mut file = File::create(&temporary)?;
            file.write_all(next.as_str().as_bytes())?;
            file.write_all(b"\n")?;
            file.sync_all()?;
        }
        fs::rename(temporary, path)?;
        self.log_change(name, actual.as_ref(), next)
    }

    // kw: mutex exclusive single writer flock
    /// Takes the hold called `name` on this store, or `None` while another process, or another
    /// `Store` in this one, has it. Each name is a hold of its own. `refs` is the store's.
    pub fn try_hold(&self, name: &str) -> Result<Option<Hold>, StoreError> {
        let file = self.hold_file(name)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Hold(file))),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(error)) => Err(StoreError::Io(error)),
        }
    }

    /// Whether there is a note in the hold called `name`: its holder's, or one that a holder
    /// left when it ended. Only [`Self::try_hold`] tells which.
    pub fn has_note(&self, name: &str) -> Result<bool, StoreError> {
        match fs::metadata(self.hold_path(name)?) {
            Ok(file) => Ok(file.len() > 0),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(StoreError::Io(error)),
        }
    }

    fn hold_path(&self, name: &str) -> Result<PathBuf, StoreError> {
        validate_ref_name(name)?;
        Ok(self.root.join(format!("{name}.lock")))
    }

    /// The file a hold is taken on. It stays: removing it while another process waits for it
    /// would let two in.
    fn hold_file(&self, name: &str) -> Result<File, StoreError> {
        Ok(OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.hold_path(name)?)?)
    }

    // kw: reflog moves versions
    /// Every value `name` has been given since history was kept, oldest first. A ref that was
    /// last moved before then has a value and no history.
    pub fn history(&self, name: &str) -> Result<Vec<RefChange>, StoreError> {
        let text = match fs::read_to_string(self.log_path(name)?) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(StoreError::Io(error)),
        };
        text.lines()
            .map(|line| {
                let corrupt = || StoreError::Corrupt(format!("unreadable history line for {name}"));
                let mut fields = line.split(' ');
                let (Some(previous), Some(next), Some(at), None) =
                    (fields.next(), fields.next(), fields.next(), fields.next())
                else {
                    return Err(corrupt());
                };
                Ok(RefChange {
                    previous: match previous {
                        "-" => None,
                        id => Some(ObjectId::parse(id)?),
                    },
                    next: ObjectId::parse(next)?,
                    at: at.parse().map_err(|_| corrupt())?,
                })
            })
            .collect()
    }

    /// Appends one line per change to `logs/<name>`. The caller holds the ref's lock.
    fn log_change(
        &self,
        name: &str,
        previous: Option<&ObjectId>,
        next: &ObjectId,
    ) -> Result<(), StoreError> {
        let path = self.log_path(name)?;
        fs::create_dir_all(path.parent().expect("log path has parent"))?;
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        let mut file = OpenOptions::new().append(true).create(true).open(path)?;
        writeln!(
            file,
            "{} {} {at}",
            previous.map_or("-", ObjectId::as_str),
            next.as_str()
        )?;
        file.sync_all()?;
        Ok(())
    }

    fn log_path(&self, name: &str) -> Result<PathBuf, StoreError> {
        validate_ref_name(name)?;
        Ok(self.root.join("logs").join(name))
    }

    fn object_path(&self, id: &ObjectId) -> Result<PathBuf, StoreError> {
        let id = ObjectId::parse(id.as_str())?;
        Ok(self.root.join("objects").join(&id.0[..2]).join(&id.0[2..]))
    }

    fn ref_path(&self, name: &str) -> Result<PathBuf, StoreError> {
        validate_ref_name(name)?;
        Ok(self.root.join("refs").join(name))
    }

    fn collect_refs(
        &self,
        directory: &PathBuf,
        prefix: &str,
        output: &mut Vec<(String, ObjectId)>,
    ) -> Result<(), StoreError> {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            // An earlier Velocity locked a ref with a file beside it, and could leave it there.
            if name.ends_with(".lock") || name.starts_with(".tmp-ref-") {
                continue;
            }
            let rel = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            if entry.file_type()?.is_dir() {
                self.collect_refs(&entry.path(), &rel, output)?;
            } else if let Some(id) = self.read_ref(&rel)? {
                output.push((rel, id));
            }
        }
        Ok(())
    }
}

fn validate_ref_name(name: &str) -> Result<(), StoreError> {
    if name.is_empty()
        || name.starts_with('/')
        || name
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(StoreError::Corrupt("invalid ref name".into()));
    }
    Ok(())
}

fn encode(object: &Object) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(object.payload.len() + 10);
    bytes.extend_from_slice(b"VSTO");
    bytes.push(FORMAT_VERSION);
    bytes.push(object.kind as u8);
    bytes.extend_from_slice(&(object.payload.len() as u32).to_be_bytes());
    bytes.extend_from_slice(&object.payload);
    bytes
}

fn decode(bytes: &[u8]) -> Result<Object, StoreError> {
    if bytes.len() < 10 || &bytes[..4] != b"VSTO" {
        return Err(StoreError::Corrupt("invalid object header".into()));
    }
    if bytes[4] != FORMAT_VERSION {
        return Err(StoreError::Corrupt("unsupported object format".into()));
    }
    let kind = ObjectKind::from_tag(bytes[5])?;
    let length = u32::from_be_bytes(bytes[6..10].try_into().expect("four-byte length")) as usize;
    if length > MAX_OBJECT_BYTES || bytes.len() != 10 + length {
        return Err(StoreError::Corrupt("invalid object length".into()));
    }
    Ok(Object {
        kind,
        payload: bytes[10..].to_vec(),
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(name: &str) -> (PathBuf, Store) {
        let root =
            std::env::temp_dir().join(format!("velocity-store-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = Store::open(&root).expect("open temporary store");
        (root, store)
    }

    #[test]
    fn objects_are_immutable_and_verified_by_their_content_hash() {
        let (root, store) = temp_store("objects");
        let object = Object {
            kind: ObjectKind::Policy,
            payload: b"policy-v1".to_vec(),
        };
        let id = store.put(&object).expect("publish object");
        assert_eq!(store.put(&object).expect("deduplicate object"), id);
        assert_eq!(store.get(&id).expect("read verified object"), object);
        fs::remove_dir_all(root).expect("remove temporary store");
    }

    #[test]
    fn every_move_of_a_ref_is_kept_in_its_history() {
        let (root, store) = temp_store("history");
        let put = |text: &str| {
            store
                .put(&Object {
                    kind: ObjectKind::State,
                    payload: text.as_bytes().to_vec(),
                })
                .expect("put")
        };
        let (first, second) = (put("one"), put("two"));
        assert!(store.history("head").expect("history").is_empty());
        store
            .compare_and_swap_ref("head", None, &first)
            .expect("first");
        store
            .compare_and_swap_ref("head", Some(&first), &second)
            .expect("second");
        // A refused move leaves no entry.
        store
            .compare_and_swap_ref("head", Some(&first), &first)
            .expect_err("stale");
        // Moving back is one more entry: nothing is erased.
        store
            .compare_and_swap_ref("head", Some(&second), &first)
            .expect("back");
        let history = store.history("head").expect("history");
        let moves: Vec<(Option<&ObjectId>, &ObjectId)> = history
            .iter()
            .map(|change| (change.previous.as_ref(), &change.next))
            .collect();
        assert_eq!(
            moves,
            [
                (None, &first),
                (Some(&first), &second),
                (Some(&second), &first)
            ]
        );
        assert!(history.iter().all(|change| change.at > 0));
        // History is not a ref.
        assert_eq!(store.refs().expect("refs").len(), 1);
        fs::remove_dir_all(root).expect("remove temporary store");
    }

    #[test]
    fn refs_advance_only_with_the_expected_head() {
        let (root, store) = temp_store("refs");
        let first = store
            .put(&Object {
                kind: ObjectKind::State,
                payload: b"state-1".to_vec(),
            })
            .expect("first object");
        let second = store
            .put(&Object {
                kind: ObjectKind::State,
                payload: b"state-2".to_vec(),
            })
            .expect("second object");
        store
            .compare_and_swap_ref("monitor-head", None, &first)
            .expect("create ref");
        assert_eq!(
            store.read_ref("monitor-head").expect("read ref"),
            Some(first.clone())
        );
        let wrong =
            ObjectId::parse("0000000000000000000000000000000000000000000000000000000000000000")
                .expect("valid id");
        assert!(matches!(
            store.compare_and_swap_ref("monitor-head", Some(&wrong), &second),
            Err(StoreError::Conflict { .. })
        ));
        store
            .compare_and_swap_ref("monitor-head", Some(&first), &second)
            .expect("advance ref");
        assert_eq!(
            store.read_ref("monitor-head").expect("read advanced ref"),
            Some(second)
        );
        fs::remove_dir_all(root).expect("remove temporary store");
    }

    #[test]
    fn what_a_killed_writer_left_does_not_stop_the_next() {
        let (root, store) = temp_store("leftover");
        let put = |text: &[u8]| {
            let (kind, payload) = (ObjectKind::State, text.to_vec());
            store.put(&Object { kind, payload }).expect("object")
        };
        let (first, second) = (put(b"one"), put(b"two"));
        store
            .compare_and_swap_ref("head", None, &first)
            .expect("first");
        // The lock an earlier Velocity left beside a ref, and a ref half written by a process
        // with the ID of this one.
        let refs = root.join("refs");
        fs::write(refs.join("head.lock"), "").expect("lock");
        let half = refs.join(format!(".tmp-ref-{}", std::process::id()));
        fs::write(half, "123").expect("half a ref");
        assert_eq!(store.refs().expect("refs").len(), 1);
        store
            .compare_and_swap_ref("head", Some(&first), &second)
            .expect("moves");
        assert_eq!(store.read_ref("head").expect("read"), Some(second));
        fs::remove_dir_all(root).expect("remove temporary store");
    }

    #[test]
    fn a_hold_keeps_others_out_until_it_is_dropped() {
        let (root, store) = temp_store("hold");
        let other = Store::open(&root).expect("the same store");
        let held = store.try_hold("ledger").expect("try").expect("free");
        assert!(other.try_hold("ledger").expect("try").is_none());
        // Another name is another hold, and refs can still move.
        assert!(other.try_hold("else").expect("try").is_some());
        // As a command that is being started has it, for a moment, when this lets go.
        let shared = held.0.try_clone().expect("share");
        drop(held);
        assert!(other.try_hold("ledger").expect("try").is_some());
        drop(shared);
        fs::remove_dir_all(root).expect("remove temporary store");
    }

    #[test]
    fn a_note_outlives_the_hold_it_was_left_in() {
        let (root, store) = temp_store("note");
        assert!(!store.has_note("ledger").expect("never held"));
        let mut held = store.try_hold("ledger").expect("try").expect("free");
        assert_eq!(held.noted().expect("read"), None);
        held.note(b"a longer note").expect("write");
        held.note(b"short").expect("write");
        assert!(store.has_note("ledger").expect("look"));
        drop(held);
        let mut held = store.try_hold("ledger").expect("try").expect("free");
        assert_eq!(held.noted().expect("read").as_deref(), Some(&b"short"[..]));
        held.clear().expect("clear");
        assert_eq!(held.noted().expect("read"), None);
        assert!(!store.has_note("ledger").expect("look"));
        fs::remove_dir_all(root).expect("remove temporary store");
    }

    #[test]
    fn writers_of_one_ref_at_the_same_time_lose_no_move() {
        let (root, _) = temp_store("writers");
        let moved = |writer: u8| {
            let store = Store::open(&root).expect("open");
            for turn in 0..20u8 {
                let (kind, payload) = (ObjectKind::State, vec![writer, turn]);
                let next = store.put(&Object { kind, payload }).expect("object");
                loop {
                    let held = store.read_ref("head").expect("read");
                    match store.compare_and_swap_ref("head", held.as_ref(), &next) {
                        Ok(()) => break,
                        Err(StoreError::Conflict { .. }) => (),
                        Err(error) => panic!("{error}"),
                    }
                }
            }
        };
        std::thread::scope(|scope| {
            for writer in 0..4 {
                scope.spawn(move || moved(writer));
            }
        });
        let history = Store::open(&root).unwrap().history("head").expect("log");
        assert_eq!(history.len(), 80);
        let mut before = None;
        for change in history {
            assert_eq!(change.previous, before);
            before = Some(change.next);
        }
        fs::remove_dir_all(root).expect("remove temporary store");
    }

    #[test]
    fn invalid_ref_names_cannot_escape_the_store_root() {
        let (root, store) = temp_store("paths");
        let object = store
            .put(&Object {
                kind: ObjectKind::State,
                payload: vec![],
            })
            .expect("object");
        assert!(matches!(
            store.compare_and_swap_ref("../outside", None, &object),
            Err(StoreError::Corrupt(_))
        ));
        fs::remove_dir_all(root).expect("remove temporary store");
    }
}
