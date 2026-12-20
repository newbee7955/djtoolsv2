//! Isolate the native LiteRT engine in a short-lived copy of this signed controller.
//! Only length-framed text and small normalized JPEGs go through anonymous pipes.
use anyhow::{ensure, Context, Result};
use std::{
    ffi::{c_void, OsStr},
    fs::OpenOptions,
    io::{Read, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr::null_mut,
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};
use windows_sys::Win32::System::{
    LibraryLoader::{
        GetProcAddress, LoadLibraryExW, SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
    },
    Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW},
};
const DLL: &str = "album-vision-1.2.0.djp";
const HASH: &str = "e5afec834fdc71f57fa14bea29db90725aa0b0b8ad80bed74a2d74402c507f18";
const IDLE: Duration = Duration::from_secs(12);
const LIMIT: usize = 2 * 1024 * 1024;
const DIM: usize = 768;
type Handle = *mut c_void;
type Reply = mpsc::SyncSender<Result<Vec<f32>>>;
struct Request(u8, Vec<u8>, Reply);
#[derive(Clone, Default)]
pub(super) struct Engine(Arc<Mutex<Option<mpsc::Sender<Request>>>>);
impl Engine {
    pub fn release(&self) {
        self.0.lock().unwrap().take();
    }
    pub fn run(&self, root: &Path, image: bool, bytes: Vec<u8>) -> Result<Vec<f32>> {
        ensure!(
            !bytes.is_empty() && bytes.len() <= if image { LIMIT } else { 2048 },
            "检索输入长度超出限制"
        );
        let (tx, rx) = mpsc::sync_channel(1);
        let mut req = Request(image as u8, bytes, tx);
        {
            let mut guard = self.0.lock().unwrap();
            loop {
                let send = guard.get_or_insert_with(|| {
                    let (send, queue) = mpsc::channel();
                    let root = root.to_owned();
                    std::thread::spawn(move || worker(root, queue));
                    send
                });
                match send.send(req) {
                    Ok(()) => break,
                    Err(err) => {
                        req = err.0;
                        *guard = None;
                    }
                }
            }
        }
        rx.recv_timeout(Duration::from_secs(100))
            .context("本地视觉引擎没有响应，请重试")?
    }
}
struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn worker(root: PathBuf, queue: mpsc::Receiver<Request>) {
    let mut child = None;
    // Keep the inexpensive queue until its last owner is dropped. Close the
    // process on timeout, including its model mapping, threads and native heap.
    loop {
        let request = if child.is_some() {
            match queue.recv_timeout(IDLE) {
                Ok(r) => r,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    child = None;
                    continue;
                }
                Err(_) => break,
            }
        } else if let Ok(r) = queue.recv() {
            r
        } else {
            break;
        };
        let Request(kind, data, reply) = request;
        let result = (|| -> Result<Vec<f32>> {
            if child.is_none() {
                #[cfg(not(test))]
                let program = std::env::current_exe()?;
                #[cfg(test)]
                let program = std::env::var_os("DJ_ALBUM_TEST_CONTROLLER")
                    .context("Test controller required")?;
                let process = Command::new(program)
                    .arg("--album-vectors")
                    .current_dir(dj_album_models::models_dir(&root))
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
                    .spawn()?;
                child = Some(Process(process));
            }
            let c = &mut child.as_mut().unwrap().0;
            let input = c.stdin.as_mut().context("无输入通道")?;
            input.write_all(&[kind])?;
            input.write_all(&(data.len() as u32).to_le_bytes())?;
            input.write_all(&data)?;
            input.flush()?;
            let mut buf = [0u8; 4 * DIM];
            c.stdout
                .as_mut()
                .context("无输出通道")?
                .read_exact(&mut buf)?;
            let v: Vec<_> = buf
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
                .collect();
            ensure!(
                v.iter().all(|n| n.is_finite())
                    && (0.95..1.05).contains(&v.iter().map(|x| x * x).sum::<f32>()),
                "语义向量无效"
            );
            Ok(v)
        })();
        if result.is_err() {
            child = None;
        }
        let _ = reply.send(
            result.context("本地推理失败，请在应用设置校验智能搜图模型，或检查相册插件完整性"),
        );
    }
}
fn lock_file(path: &Path, len: u64, sha: &str) -> Result<std::fs::File> {
    // Hold read-only sharing across hash, load and inference.
    let guard = OpenOptions::new().read(true).share_mode(1).open(path)?;
    ensure!(
        dj_album_models::sha256_file(path, len)? == sha,
        "模型或本地运行库校验失败"
    );
    Ok(guard)
}
pub(crate) fn serve() -> Result<()> {
    let base = std::env::current_exe()?;
    let file = base.parent().unwrap().join("bundled").join(DLL);
    let _dll = lock_file(&file, 61988352, HASH)?;
    let model = dj_album_models::find_group("vision")?.assets[0];
    let _model = lock_file(Path::new(model.file_name), model.bytes, model.sha256)?;
    let wide: Vec<_> = file.as_os_str().encode_wide().chain(Some(0)).collect();
    // The worker has a single verified absolute library and no application
    // directory / current directory DLL fallback. Exports follow C API 1.2.
    unsafe {
        ensure!(SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) != 0);
        let lib = LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        ensure!(!lib.is_null(), "无法加载本地视觉引擎");
        macro_rules! bind {
            ($name:ident, ($($t:ty),*) -> $out:ty) => {
                let $name=std::mem::transmute::<unsafe extern "system" fn()->isize, unsafe extern "C" fn($($t),*)->$out>(
                  GetProcAddress(lib,concat!("litert_lm_",stringify!($name),"\0").as_ptr()).context("本地视觉引擎版本不兼容")?);
            };
        }
        bind!(embedding_engine_settings_create,(*const u8,*const u8,*const u8,*const u8,*mut Handle)->i32);
        bind!(embedding_engine_settings_set_max_input_length,(Handle,i32)->i32);
        bind!(embedding_engine_settings_set_num_threads,(Handle,i32)->i32);
        bind!(embedding_engine_settings_set_vision_tokens_per_image,(Handle,i32)->i32);
        bind!(embedding_engine_settings_set_cache_dir,(Handle,*const u8)->i32);
        bind!(embedding_engine_create,(Handle,*mut Handle)->i32);
        bind!(embedding_engine_settings_delete,(Handle)->());
        bind!(embedding_options_create,(*mut Handle)->i32);
        bind!(embedding_options_set_normalize,(Handle,bool)->i32);
        bind!(input_data_create,(i32,*const u8,usize,*mut Handle)->i32);
        bind!(embedding_engine_compute_embedding,(Handle,*const Handle,usize,Handle,*mut Handle)->i32);
        bind!(embedding_response_get_size,(Handle,*mut usize)->i32);
        bind!(embedding_response_get_values,(Handle,*mut *const f32)->i32);
        bind!(embedding_response_delete,(Handle)->());
        bind!(input_data_delete,(Handle)->());
        bind!(embedding_engine_delete,(Handle)->());
        bind!(embedding_options_delete,(Handle)->());
        let (mut settings, mut engine, mut opts) = (null_mut(), null_mut(), null_mut());
        let check = |n: i32| -> Result<()> {
            ensure!(n == 0, "视觉引擎错误 {n}");
            Ok(())
        };
        let cpu = b"cpu\0".as_ptr();
        // The process working directory is the profile's model directory.
        check(embedding_engine_settings_create(
            b"visual.litertlm\0".as_ptr(),
            cpu,
            cpu,
            std::ptr::null(),
            &mut settings,
        ))?;
        let threads =
            std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2).min(3));
        check(embedding_engine_settings_set_num_threads(
            settings,
            threads as i32,
        ))?;
        // Bound the text graph workspace. LiteRT chunks longer requests.
        check(embedding_engine_settings_set_max_input_length(
            settings, 128,
        ))?;
        check(embedding_engine_settings_set_vision_tokens_per_image(
            settings, 70,
        ))?;
        check(embedding_engine_settings_set_cache_dir(
            settings,
            b":nocache\0".as_ptr(),
        ))?;
        check(embedding_engine_create(settings, &mut engine))?;
        embedding_engine_settings_delete(settings);
        check(embedding_options_create(&mut opts))?;
        check(embedding_options_set_normalize(opts, true))?;
        let mut reader = std::io::stdin().lock();
        let mut writer = std::io::stdout().lock();
        // Fail closed if native inference hangs, even if the parent is closed.
        let (pulse, beat) = mpsc::channel::<()>();
        std::thread::spawn(move || loop {
            match beat.recv_timeout(Duration::from_secs(75)) {
                Ok(()) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => std::process::exit(2),
            }
        });
        let mut hdr = [0u8; 5];
        while reader.read_exact(&mut hdr).is_ok() {
            let _ = pulse.send(());
            let len = u32::from_le_bytes(hdr[1..].try_into()?) as usize;
            ensure!(hdr[0] <= 1 && len > 0 && len <= if hdr[0] == 0 { 2048 } else { LIMIT });
            let mut data = vec![0; len];
            reader.read_exact(&mut data)?;
            let (mut input, mut response) = (null_mut(), null_mut());
            check(input_data_create(
                hdr[0] as i32,
                data.as_ptr(),
                len,
                &mut input,
            ))?;
            check(embedding_engine_compute_embedding(
                engine,
                &input,
                1,
                opts,
                &mut response,
            ))?;
            input_data_delete(input);
            let mut n = 0usize;
            let mut values = std::ptr::null();
            check(embedding_response_get_size(response, &mut n))?;
            check(embedding_response_get_values(response, &mut values))?;
            ensure!(n == DIM && !values.is_null());
            let buf = std::slice::from_raw_parts(values.cast::<u8>(), 4 * n);
            writer.write_all(buf)?;
            writer.flush()?;
            embedding_response_delete(response);
        }
        embedding_options_delete(opts);
        embedding_engine_delete(engine);
    }
    Ok(())
}
