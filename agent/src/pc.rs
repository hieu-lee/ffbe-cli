//! The game as a Windows program (https://github.com/hieu-lee/ffbe-pc). It runs the same
//! libgame.so, with addresses as they are, so the agent can stay a process of its own: it reads the
//! memory of the game, and touches are messages to its window ("ExviusTouch", see `take_touch` in
//! its `src/main.cpp`). That needs neither the mouse nor the focus.
//!
//! `ffbe-agent serve FOLDER` starts the game of that folder unless it runs, and answers until it
//! ends. It has to run on the desktop of the user, to see the window. `ffbe-agent ask SECONDS` hands
//! the request on its input to that one: programs of WSL cannot reach 127.0.0.1 of Windows. `ffbe-agent
//! lookup` answers what needs only the tables by itself, and `ffbe-agent look` what only looks at the game that runs: a new
//! version can so be tried while another one plays.

use crate::data::top;
use crate::touch::Deliver;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{exit, Command};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, WPARAM};
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, VirtualQueryEx, FILE_MAP_ALL_ACCESS, MEMORY_BASIC_INFORMATION, MEM_COMMIT, MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::System::ProcessStatus::K32EnumProcesses;
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, OpenProcess, QueryFullProcessImageNameW, SetThreadPriority, TerminateProcess, WaitForSingleObject, CREATE_NO_WINDOW, INFINITE, PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, PROCESS_VM_READ, THREAD_PRIORITY_HIGHEST, THREAD_PRIORITY_LOWEST,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetPropW, GetWindowThreadProcessId, IsIconic, PostMessageW, RegisterWindowMessageW, ShowWindowAsync, SW_SHOWNOACTIVATE, WM_KEYDOWN, WM_KEYUP,
};

/// The running game; the handles are those of its process and window.
struct Game { process: usize, window: usize, data: String, online: bool }
static GAME: OnceLock<Game> = OnceLock::new();

fn game() -> &'static Game {
    GAME.get().expect("game")
}

pub fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["serve", folder] => serve(Path::new(folder)),
        ["lookup"] => lookup(),
        ["look"] => look(),
        ["ask", seconds] => {
            let _ = ask(seconds.parse().unwrap_or(30));
        }
        _ => exit(2),
    }
}

/// Program and title of its window, for the game in this folder: Exvius Offline or FFBE ReVision.
fn game_in(folder: &Path) -> (&'static str, &'static str) {
    if folder.join("Exvius.exe").exists() { ("Exvius.exe", "Exvius") } else { ("ReVision.exe", "FFBE ReVision") }
}

/// Without an answer nothing is printed. The CLI keeps the input open while it waits: when it was stopped, this
/// ends too, and with it the request.
fn ask(seconds: u64) -> std::io::Result<()> {
    let request = request()?;
    let port = crate::port_of(&own_folder()?.to_string_lossy());
    let mut s = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(500))?;
    s.set_read_timeout(Some(Duration::from_secs(seconds)))?;
    s.write_all(format!("{}\n", request.trim()).as_bytes())?;
    let mut reply = Vec::new();
    s.read_to_end(&mut reply)?;
    std::io::stdout().write_all(&reply)
}

/// The line on the input. When the input ends, the CLI was stopped, and this program ends too.
fn request() -> std::io::Result<String> {
    let mut request = String::new();
    std::io::stdin().read_line(&mut request)?;
    std::thread::spawn(|| {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        exit(1);
    });
    Ok(request)
}

/// The folder of the game: this program is FOLDER\ffbe-cli\agent.exe.
fn own_folder() -> std::io::Result<PathBuf> {
    Ok(std::env::current_exe()?.ancestors().nth(2).unwrap_or(Path::new("")).to_path_buf())
}

/// Where the game of this folder keeps its data.
fn data_in(folder: &Path) -> String {
    let settings = std::fs::read_to_string(folder.join("settings.json")).unwrap_or_default();
    top(&settings, "data").map_or_else(|| folder.join("data"), PathBuf::from).to_string_lossy().into_owned()
}

/// `ffbe-agent lookup` answers a question that needs only the tables, and neither needs nor starts the game.
fn lookup() {
    let (Ok(request), Ok(folder)) = (request(), own_folder()) else { exit(1) };
    // Without a process there is no memory to read.
    let _ = GAME.set(Game { process: 0, window: 0, data: data_in(&folder), online: game_in(&folder).0 == "ReVision.exe" });
    priority(false);
    let _ = std::io::stdout().write_all(crate::lookup(&request).as_bytes());
}

/// `ffbe-agent look` answers a request that touches nothing, beside an agent that plays. It never starts the game, and does
/// without its window, which a program that WSL starts may not see.
fn look() {
    let (Ok(request), Ok(folder)) = (request(), own_folder()) else { exit(1) };
    priority(false);
    let (program, title) = game_in(&folder);
    let (mut all, mut size) = ([0; 4096], 0);
    unsafe { K32EnumProcesses(all.as_mut_ptr(), size_of_val(&all) as u32, &mut size) };
    let id = all[..size as usize / size_of::<u32>()].iter().find(|id| runs(**id, &folder.join(program)));
    let Some(id) = id else { exit(1) };
    let process = unsafe { OpenProcess(PROCESS_VM_READ | PROCESS_QUERY_INFORMATION, 0, *id) } as usize;
    let _ = GAME.set(Game { process, window: 0, data: data_in(&folder), online: title == "FFBE ReVision" });
    let _ = std::io::stdout().write_all(crate::look(&request).as_bytes());
}

fn serve(folder: &Path) {
    let (program, title) = game_in(folder);
    let program = folder.join(program);
    let mut found = find(&program, title);
    if found.is_none() && Command::new(&program).current_dir(folder).spawn().is_ok() {
        for _ in 0..600 {
            std::thread::sleep(Duration::from_millis(100));
            found = find(&program, title);
            if found.is_some() {
                break;
            }
        }
    }
    let Some((window, id)) = found else { exit(1) };
    let process = unsafe { OpenProcess(PROCESS_VM_READ | PROCESS_QUERY_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, id) } as usize;
    if process == 0 {
        exit(1);
    }
    // Everything the agent remembers is of this one process.
    std::thread::spawn(move || {
        unsafe { WaitForSingleObject(process as _, INFINITE) };
        exit(0);
    });
    let _ = GAME.set(Game { process, window: window as usize, data: data_in(folder), online: title == "FFBE ReVision" });
    crate::serve(crate::port_of(&folder.to_string_lossy()), false);
}

/// The window and the process of the game that runs from this file. Its questions about the download
/// have the same title but another class, and the window of a game that ends has no title any more.
fn find(program: &Path, title: &str) -> Option<(HWND, u32)> {
    let [class, title] = ["SDL_app", title].map(wide);
    let mut window = null_mut();
    loop {
        window = unsafe { FindWindowExW(null_mut(), window, class.as_ptr(), title.as_ptr()) };
        if window.is_null() {
            return None;
        }
        let mut id = 0;
        unsafe { GetWindowThreadProcessId(window, &mut id) };
        if runs(id, program) {
            return Some((window, id));
        }
    }
}

/// Whether the process with this number runs from this file.
fn runs(id: u32, program: &Path) -> bool {
    let (mut path, mut n) = ([0u16; 1024], 1024);
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if process.is_null() || QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut n) == 0 {
            n = 0;
        }
        CloseHandle(process);
    }
    String::from_utf16_lossy(&path[..n as usize]).eq_ignore_ascii_case(&program.to_string_lossy())
}

/// Copy `n` bytes of the game's memory; false when it cannot be read.
pub fn read(a: u64, to: *mut u8, n: usize) -> bool {
    unsafe { ReadProcessMemory(game().process as _, a as _, to.cast(), n, null_mut()) != 0 }
}

/// Load address of libgame.so: the first ARM64 library in the process.
pub fn library() -> Option<u64> {
    libraries(|_| true)
}

/// Load address of the library that has these bytes at this place.
pub fn library_with(at: u64, bytes: &[u8]) -> Option<u64> {
    libraries(|base| {
        let mut there = vec![0; bytes.len()];
        read(base + at, there.as_mut_ptr(), bytes.len()) && there == bytes
    })
}

/// The first ARM64 library that `is` the one. The PC version puts all of them into one allocation, each at the next 64 KiB.
fn libraries(is: impl Fn(u64) -> bool) -> Option<u64> {
    let mut m: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    let (mut at, mut home) = (0u64, null_mut());
    // An ELF header, with the machine at byte 18.
    let library = |at: u64| crate::rd::<[u8; 20]>(at).is_some_and(|h| h.starts_with(b"\x7fELF") && h[18] == 183);
    while unsafe { VirtualQueryEx(game().process as _, at as _, &mut m, size_of_val(&m)) } != 0 {
        at = m.BaseAddress as u64;
        let end = at + m.RegionSize as u64;
        if m.BaseAddress == m.AllocationBase && library(at) {
            home = m.AllocationBase;
        }
        if m.AllocationBase == home && m.State == MEM_COMMIT {
            if let Some(found) = (at..end).step_by(0x10000).find(|at| library(*at) && is(*at)) {
                return Some(found);
            }
        }
        at = end;
    }
    None
}

/// The clock that the game notes its frames with, in nanoseconds.
pub fn now() -> u64 {
    let (mut t, mut second) = (0, 1);
    unsafe {
        QueryPerformanceCounter(&mut t);
        QueryPerformanceFrequency(&mut second);
    }
    (t as u128 * 1_000_000_000 / second as u128) as u64
}

/// Where the game keeps its tables, and Exvius Offline its save. Those of ReVision come from `refresh`.
pub fn package_dir() -> String {
    format!("{}/files/exvius", data_dir())
}

/// Is it FFBE ReVision? Its save is on a server, and its tables are encrypted.
pub fn online() -> bool {
    game().online
}

/// Make the tables of ReVision readable, again after the game has loaded new ones.
/// The game loads each under another name and renames it when it is whole, which changes the time of the folder.
pub fn refresh() {
    static SEEN: Mutex<Option<[Option<SystemTime>; 2]>> = Mutex::new(None);
    if !online() {
        return;
    }
    let data = PathBuf::from(data_dir());
    let now = crate::files::ENCRYPTED.map(|f| data.join("files").join(f).metadata().and_then(|m| m.modified()).ok());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if *seen != Some(now) {
        crate::tables::prepare(&data);
        crate::data::clear();
        *seen = Some(now);
    }
}

pub const THREAD: &str = "ffbe-agent";

/// Make this thread run before others, so that a tap comes in its frame on a busy PC, or after them.
pub fn priority(high: bool) {
    unsafe { SetThreadPriority(GetCurrentThread(), if high { THREAD_PRIORITY_HIGHEST } else { THREAD_PRIORITY_LOWEST }) };
}

/// The agent takes no more requests: lookups that still run need no end.
pub fn ended() {
    exit(0);
}

/// What is `/data/data/<package>` on a phone.
pub fn data_dir() -> String {
    game().data.clone()
}

/// The program that writes a file of a zip archive to its output.
pub fn unzip(pack: &str, file: &str) -> Command {
    let mut c = Command::new("tar.exe");
    c.args(["-xOf", pack, file]).creation_flags(CREATE_NO_WINDOW);
    c
}

/// End the game: it hangs, so it cannot do that itself.
pub fn quit() -> ! {
    unsafe {
        TerminateProcess(game().process as _, 1);
        WaitForSingleObject(game().process as _, 10_000);
    }
    exit(0)
}

/// Bring the window back: the game sleeps while it is minimised.
pub fn wake() -> String {
    unsafe { ShowWindowAsync(game().window as _, SW_SHOWNOACTIVATE) };
    String::new()
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn post(message: u32, w: WPARAM, l: LPARAM) -> Result<(), String> {
    if unsafe { PostMessageW(game().window as _, message, w, l) } == 0 { Err("no window".into()) } else { Ok(()) }
}

/// Press a key, given by its Android code, and let the game take it before the next input.
pub fn key(code: u32) -> String {
    // Virtual key and scan code: Escape is Android's Back.
    let (key, scan) = match code {
        4 => (0x1b, 0x01),
        66 => (0x0d, 0x1c),
        _ => return "!the PC version has only the keys back and enter\n".into(),
    };
    let r = post(WM_KEYDOWN, key, 1 | scan << 16).and_then(|()| post(WM_KEYUP, key, 1 | scan << 16 | 0xc000_0000));
    let t = crate::Span::new();
    while r.is_ok() && !t.over(Duration::from_millis(100), 3) {
        std::thread::sleep(Duration::from_millis(16));
    }
    r.map_or_else(|e| format!("!key: {e}\n"), |()| String::new())
}

/// Both the message that asks the game for the places in the arena and the property that tells how that went (ranking.cpp of the
/// PC version).
const RANKING: &str = "ExviusRanking";

/// How many messages came, and in the lowest four bits how the last one went; 0 when the game takes none.
pub fn ranking_state() -> u32 {
    unsafe { GetPropW(game().window as _, wide(RANKING).as_ptr()) as u32 }
}

pub fn ask_ranking() -> Result<(), String> {
    post(unsafe { RegisterWindowMessageW(wide(RANKING).as_ptr()) }, 0, 0)
}

/// Both the message that asks something of the page over the game and the property that tells of it (web.h of the PC version).
const PAGE: &str = "ExviusPage";
/// How long the browser may take for an answer.
const PATIENCE: Duration = Duration::from_secs(3);

/// 0 this game tells nothing of its pages, 1 none is open, 2 one loads, 3 it is there.
pub fn page_state() -> u32 {
    unsafe { GetPropW(game().window as _, wide(PAGE).as_ptr()) as u32 }
}

/// The browser takes no input while the window is minimised.
pub fn show_window() {
    if unsafe { IsIconic(game().window as _) } != 0 {
        wake();
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// Ask the browser of the game one thing about its page, "COMMAND {JSON}". Where the page lies, in pixels of the game's screen, and
/// the answer. Both go through a piece of memory that has the number of the message in its name.
pub fn ask_page(question: &str) -> Result<([f32; 4], String), String> {
    /// `PageQuestion` of web.h, before the text.
    #[repr(C)]
    struct Head { state: AtomicI32, size: u32, at: [f32; 4] }
    const ROOM: usize = 2 << 20;
    const HEAD: usize = size_of::<Head>();
    /// Closes it also when this gives up; the game keeps what it has open.
    struct Memory(HANDLE, MEMORY_MAPPED_VIEW_ADDRESS);
    impl Drop for Memory {
        fn drop(&mut self) {
            unsafe {
                UnmapViewOfFile(self.1);
                CloseHandle(self.0);
            }
        }
    }
    static LAST: AtomicU32 = AtomicU32::new(0);
    if question.len() > ROOM - HEAD {
        return Err("the question is too long".into());
    }
    // No other process asks with the same number.
    let number = u64::from(std::process::id()) << 32 | u64::from(LAST.fetch_add(1, Ordering::Relaxed));
    let name = wide(&format!("Local\\ExviusPage-{number}"));
    let memory = unsafe {
        let file = CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), PAGE_READWRITE, 0, ROOM as u32, name.as_ptr());
        if file.is_null() {
            return Err("no memory for a question to the page".into());
        }
        Memory(file, MapViewOfFile(file, FILE_MAP_ALL_ACCESS, 0, 0, 0))
    };
    let start = memory.1.Value.cast::<u8>();
    if start.is_null() {
        return Err("no memory for a question to the page".into());
    }
    let head = start.cast::<Head>();
    unsafe {
        std::ptr::copy_nonoverlapping(question.as_ptr(), start.add(HEAD), question.len());
        (*head).size = question.len() as u32;
    }
    post(unsafe { RegisterWindowMessageW(wide(PAGE).as_ptr()) }, number as WPARAM, 0)?;
    let t = Instant::now();
    let state = loop {
        match unsafe { (*head).state.load(Ordering::Acquire) } {
            0 if t.elapsed() > PATIENCE => return Err("the page over the game does not answer".into()),
            0 => std::thread::sleep(Duration::from_millis(2)),
            state => break state,
        }
    };
    match state {
        1 => unsafe {
            let text = std::slice::from_raw_parts(start.add(HEAD), ((*head).size as usize).min(ROOM - HEAD));
            Ok(((*head).at, String::from_utf8_lossy(text).into_owned()))
        },
        2 => Err("the page has gone".into()),
        4 => Err("the page over the game is too long to read".into()),
        _ => Err("the browser of the game refuses this".into()),
    }
}

/// Hands touches to the game, as this message.
pub struct Finger { message: u32 }

impl Finger {
    pub fn new() -> Result<Finger, String> {
        let name = wide("ExviusTouch");
        if unsafe { GetPropW(game().window as _, name.as_ptr()) }.is_null() {
            return Err("this version of the PC game takes no touches, a newer one is needed".into());
        }
        Ok(Finger { message: unsafe { RegisterWindowMessageW(name.as_ptr()) } })
    }

    pub fn touch(&self, f: impl FnOnce(&mut Deliver) -> Result<(), String>) -> Result<(), String> {
        // Asleep it would drop them.
        if unsafe { IsIconic(game().window as _) } != 0 && crate::undrawn() > Duration::from_millis(200) {
            wake();
            let t = crate::Span::new();
            while !t.over(Duration::ZERO, 2) {
                std::thread::sleep(Duration::from_millis(16));
            }
        }
        let zoom = crate::zoom();
        f(&mut |act, (x, y)| {
            let (x, y) = ((x / zoom).max(0.0) as u16, (y / zoom).max(0.0) as u16);
            post(self.message, act as WPARAM, (u32::from(y) << 16 | u32::from(x)) as LPARAM)
        })
    }
}
