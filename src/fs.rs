use crate::cache::{BlockCache, CacheMgr, BLOCK};
use crate::config::MountInstance;
use crate::dav::{DavClient, DavEntry};
use crate::metastore::MetaStore;
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};
use winfsp::filesystem::{
    DirInfo, FileInfo, FileSecurity, FileSystemContext, OpenFileInfo, VolumeInfo, WideNameInfo,
};
use winfsp::host::{FileSystemHost, FileSystemParams, OperationGuardStrategy, VolumeParams};
use winfsp::{FspError, FspInit, Result as FspResult, U16CStr};
use winfsp_sys::{FILE_ACCESS_RIGHTS, FILE_FLAGS_AND_ATTRIBUTES};

const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
const FILE_DIRECTORY_FILE: u32 = 0x0000_0001;

/// 卷容量来源：服务端配额 / 本地缓存上限
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeSource {
    /// WebDAV 服务端返回的 quota 属性，是网盘真实容量
    Quota,
    /// 服务端不支持 quota（如 123pan），退化为「最大缓存 - 已缓存占用」
    Cache,
}

#[derive(Clone, Copy, Debug)]
pub struct VolumeStats {
    pub total: u64,
    pub free: u64,
    pub used: u64,
    pub source: VolumeSource,
}

pub type SharedVolume = Arc<Mutex<VolumeStats>>;

/// 缓存目录当前占用（缓存文件都在同一层，直接求和）
fn dir_usage(path: &str) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

fn human_size(bytes: u64) -> String {
    const K: f64 = 1024.0;
    let b = bytes as f64;
    if b >= K * K * K {
        format!("{:.1} GB", b / (K * K * K))
    } else if b >= K * K {
        format!("{:.1} MB", b / (K * K))
    } else if b >= K {
        format!("{:.1} KB", b / K)
    } else {
        format!("{} B", bytes)
    }
}

/// 上传断点记录：文件名按远端路径哈希，内容是「已确认写入远端的字节数」。
/// 放在缓存目录下的 _upload 子目录，和文件缓存分开，清理缓存时不会误伤。
fn upload_state_path(cache_dir: &str, path: &str) -> std::path::PathBuf {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in path.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    std::path::Path::new(cache_dir)
        .join("_upload")
        .join(format!("{:016x}.state", h))
}

fn load_upload_offset(cache_dir: &str, path: &str) -> u64 {
    std::fs::read_to_string(upload_state_path(cache_dir, path))
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0)
}

fn save_upload_offset(cache_dir: &str, path: &str, sent: u64) {
    let p = upload_state_path(cache_dir, path);
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(p, sent.to_string());
}

fn clear_upload_offset(cache_dir: &str, path: &str) {
    let _ = std::fs::remove_file(upload_state_path(cache_dir, path));
}

/// 只算命中的本地缓存占用，绝不联网。
/// 这个函数在 UI 线程里被调用，一旦发网络请求就可能把整个界面冻住。
pub fn detect_volume(cfg: &MountInstance) -> VolumeStats {
    let _ = std::fs::create_dir_all(&cfg.cache_dir);
    let limit = crate::cache::CACHE_LIMIT_GB * 1024 * 1024 * 1024;
    let used = dir_usage(&cfg.cache_dir).min(limit);
    VolumeStats {
        total: limit,
        free: limit.saturating_sub(used),
        used,
        source: VolumeSource::Cache,
    }
}

/// 服务端配额只能在后台线程问。
/// 网络慢或服务端不支持时耗时可达十几秒，放 UI 线程就是假死。
pub fn fetch_quota(cfg: &MountInstance) -> Option<VolumeStats> {
    let dav = DavClient::from_config(cfg).ok()?;
    let (used, available) = dav.quota()?;
    let total = used.saturating_add(available);
    Some(VolumeStats {
        total,
        free: available,
        used,
        source: VolumeSource::Quota,
    })
}

/// 后台刷新配额：拿到真实配额就换成配额，拿不到保留原有数值
pub fn refresh_volume(cfg: &MountInstance, shared: &SharedVolume) {
    if let Some(stats) = fetch_quota(cfg) {
        if let Ok(mut guard) = shared.lock() {
            *guard = stats;
        }
    } else {
        let local = detect_volume(cfg);
        if let Ok(mut guard) = shared.lock() {
            // 服务端不给配额时只更新本地缓存占用，别把已有配额覆盖掉
            if guard.source != VolumeSource::Quota {
                *guard = local;
            }
        }
    }
}

fn norm(raw: &str) -> String {
    raw.replace('\\', "/").trim_matches('/').to_string()
}

fn now_filetime() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .saturating_mul(10_000_000)
        .saturating_add(116_444_736_000_000_000)
}

/// Unix 秒 → FILETIME，用来把远端 getlastmodified 投影成原生文件时间
fn unix_to_filetime(secs: u64) -> u64 {
    secs.saturating_mul(10_000_000)
        .saturating_add(116_444_736_000_000_000)
}

/// 超过这个大小的文件改为按需分块读取（流式），不再整文件下载
const STREAM_THRESHOLD: u64 = 8 * 1024 * 1024;
/// 每次网络请求抓的连续数据量。4 MiB 在百兆网盘上约 0.3 秒，
/// 足够大以摊薄请求往返，又不至于让首帧等太久。
const STREAM_SEG: u64 = 4 * 1024 * 1024;
/// 缓冲区最多缓存多少「还没被读走的数据」。
/// 顺序播放时后台线程一直把它填满，播放器读多快就下多快，
/// 相当于一条真正连续的下行流，不再一块一块等。
const STREAM_MAX: u64 = 48 * 1024 * 1024;
/// 缓冲前缀保留量：读指针后面留这么多，往回拖一点进度条不用重下
const STREAM_KEEP: u64 = 4 * 1024 * 1024;
/// 跳到新位置后的第一段只抓 1 MiB：让「拖动进度条」尽快出画面，
/// 后续再按 STREAM_SEG 整段追加。
const STREAM_FIRST: u64 = 1024 * 1024;
/// 头部缓存区：前 8 MiB 内的读取走本地块缓存
const HEAD_ZONE: u64 = 8 * 1024 * 1024;
/// 尾部缓存区：最后 4 MiB（mkv/mp4 的索引和时长信息常在这里）
const TAIL_ZONE: u64 = 4 * 1024 * 1024;

/// 大文件的流式读取状态。
///
/// 旧实现是「当前块 + 预取块」，读请求一旦跨块，整块作废要重新下载，
/// 实测顺序读只有 6 MB/s（同一条链接直连有 17 MB/s），4K 根本不够。
/// 现在改成连续缓冲：一段一段往后追加，读请求落在缓冲里立刻返回，
/// 落在末尾就等追加，超出缓冲范围（拖动进度条）才清空重建。
pub struct StreamState {
    path: String,
    total: u64,
    dav: DavClient,
    /// 头部/尾部字节块缓存（「时长」这类属性读取命中这里就不用联网）
    blocks: BlockCache,
    inner: Mutex<Buf>,
    cv: Condvar,
    /// 给后台填充线程升级成 Arc 用（避免用裸指针造假 Arc）
    weak: Mutex<Weak<StreamState>>,
}

struct Buf {
    /// 缓冲区第一个字节在文件里的偏移
    start: u64,
    /// [start, start + data.len()) 这一段连续数据
    data: Vec<u8>,
    /// 这轮缓冲的重建编号：重建后旧线程抓回来的数据要丢掉
    gen: u64,
    /// 是否已经拉到文件末尾
    eof: bool,
    /// 连续失败次数
    fails: u32,
    /// 读端当前的位置：预读只按「比读端超前多少」来控制，
    /// 不再按缓冲绝对长度判断 —— 之前用绝对长度当闸门，缓冲涨到 49MB
    /// （比上限多出一个 4MB 段）后就再也不肯下载，播放器卡到 20 秒超时。
    pos: u64,
    /// 正在下载的那一轮缓冲的编号。
    /// 用「代次」而不是布尔量：拖动进度条后旧线程还在跑，
    /// 只要它记的代次已经过时，就允许立刻起新线程去抓用户要的位置，
    /// 不用干等旧请求返回（以前这一等就是 0.5–1 秒）。
    busy_gen: Option<u64>,
}

impl StreamState {
    fn new(path: String, total: u64, dav: DavClient, blocks: BlockCache) -> Arc<Self> {
        let state = Arc::new(Self {
            path,
            total,
            dav,
            blocks,
            inner: Mutex::new(Buf {
                start: 0,
                data: Vec::new(),
                gen: 0,
                eof: false,
                fails: 0,
                pos: 0,
                busy_gen: None,
            }),
            cv: Condvar::new(),
            weak: Mutex::new(Weak::new()),
        });
        if let Ok(mut w) = state.weak.lock() {
            *w = Arc::downgrade(&state);
        }
        state
    }

    fn end_of(b: &Buf) -> u64 {
        b.start + b.data.len() as u64
    }

    /// 把读端后面已经看过的数据丢掉，只保留 STREAM_KEEP
    fn trim(b: &mut Buf) {
        if b.pos > b.start + STREAM_KEEP {
            let drop_n = ((b.pos - STREAM_KEEP - b.start) as usize).min(b.data.len());
            if drop_n > 0 {
                b.data.drain(..drop_n);
                b.start += drop_n as u64;
            }
        }
    }

    /// 读取 [offset, offset+len)
    fn read(&self, buffer: &mut [u8], offset: u64) -> FspResult<u32> {
        if offset >= self.total {
            return Ok(0);
        }
        let want = std::cmp::min(buffer.len() as u64, self.total - offset) as usize;

        // 头部/尾部的读取（资源管理器取「时长」就是读这里）先看本地块缓存，
        // 命中就完全不联网，列目录时「时长」列能立刻出来。
        if offset < HEAD_ZONE || offset >= self.total.saturating_sub(TAIL_ZONE) {
            let idx = offset / BLOCK;
            let base = idx * BLOCK;
            if offset + want as u64 <= base + BLOCK {
                if let Some(data) = self.blocks.get(&self.path, idx) {
                    let rel = (offset - base) as usize;
                    if data.len() >= rel + want {
                        buffer[..want].copy_from_slice(&data[rel..rel + want]);
                        return Ok(want as u32);
                    }
                }
            }
        }

        // 先把缓冲定位到能覆盖这次请求的位置
        {
            let mut b = self.inner.lock().unwrap();
            let end = Self::end_of(&b);
            if offset < b.start || offset > end {
                // 跳转（拖进度条 / 读文件尾）：丢掉旧数据，从 offset 重新开始
                b.start = offset;
                b.data.clear();
                b.gen = b.gen.wrapping_add(1);
                b.eof = false;
                b.fails = 0;
                b.pos = offset;
                self.cv.notify_all();
            }
        }
        self.spawn_filler();

        // 等数据到位。正常顺序播放这里几乎不等：
        // 后台线程早就把后面几十 MB 备好了。
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let mut b = self.inner.lock().unwrap();
            let end = Self::end_of(&b);
            if offset >= b.start && offset < end {
                let rel = (offset - b.start) as usize;
                let avail = (end - offset) as usize;
                if avail >= want {
                    buffer[..want].copy_from_slice(&b.data[rel..rel + want]);
                    b.pos = offset + want as u64;
                    // 读端后面的老数据定期丢掉，防止缓冲无限增长
                    Self::trim(&mut b);
                    drop(b);
                    self.spawn_filler();
                    return Ok(want as u32);
                }
                // 只够一部分：已到文件尾就短读，否则继续等
                if b.eof {
                    let n = avail;
                    buffer[..n].copy_from_slice(&b.data[rel..rel + n]);
                    b.pos = offset + n as u64;
                    return Ok(n as u32);
                }
            } else if b.eof {
                return Ok(0);
            }
            // 有部分数据先给出去，别让播放器直接报错；剩下的下一次读再来
            let partial = if offset >= b.start && offset < end {
                let rel = (offset - b.start) as usize;
                let n = (end - offset) as usize;
                buffer[..n].copy_from_slice(&b.data[rel..rel + n]);
                n
            } else {
                0
            };
            if b.fails >= 3 {
                if partial > 0 {
                    return Ok(partial as u32);
                }
                return Err(FspError::WIN32(1));
            }
            if Instant::now() > deadline {
                if partial > 0 {
                    return Ok(partial as u32);
                }
                // 真的一条数据都没等到：记一条，方便事后判断是网盘限速还是写错了
                crate::tray::log(&format!(
                    "流式读取超时 offset={} 缓冲起点={} 已缓存={} 失败次数={}",
                    offset,
                    b.start,
                    b.data.len(),
                    b.fails
                ));
                return Err(FspError::WIN32(1));
            }
            let (g, _) = self.cv.wait_timeout(b, Duration::from_millis(300)).unwrap();
            drop(g);
            // 没人下载就催一下（比如上一轮正好填满缓冲后退出）
            self.spawn_filler();
        }
    }

    /// 后台填充：当前这一代没人干活、缓冲没满、也没到文件尾时启动一个线程
    fn spawn_filler(&self) {
        let gen;
        {
            let mut b = self.inner.lock().unwrap();
            if b.busy_gen == Some(b.gen) || b.eof || b.fails >= 3 {
                return;
            }
            // 闸门 = 「比读端超前多少」，不是缓冲绝对大小。
            // 缓冲允许略微超出（按 4MB 段追加），超出的部分靠 trim 回收。
            Self::trim(&mut b);
            if Self::end_of(&b).saturating_sub(b.pos) >= STREAM_MAX {
                return;
            }
            if Self::end_of(&b) >= self.total {
                return;
            }
            gen = b.gen;
            b.busy_gen = Some(gen);
        }
        let me = self.weak.lock().ok().and_then(|w| w.upgrade());
        let Some(me) = me else {
            if let Ok(mut b) = self.inner.lock() {
                if b.busy_gen == Some(gen) {
                    b.busy_gen = None;
                }
            }
            return;
        };
        std::thread::spawn(move || me.fill_loop(gen));
    }

    /// 连续往后追加，直到缓冲填满 / 到文件尾 / 连续失败
    fn fill_loop(&self, my_gen: u64) {
        loop {
            let (pos, need) = {
                let b = self.inner.lock().unwrap();
                let end = Self::end_of(&b);
                if b.gen != my_gen
                    || b.eof
                    || b.fails >= 3
                    || Self::end_of(&b).saturating_sub(b.pos) >= STREAM_MAX
                    || end >= self.total
                {
                    (0, 0)
                } else {
                    // 缓冲是空的：说明刚跳到新位置（或刚开始播），
                    // 先抓一小段让播放器尽快拿到第一帧，之后再按整段抓。
                    let seg = if b.data.is_empty() { STREAM_FIRST } else { STREAM_SEG };
                    (end, std::cmp::min(seg, self.total - end))
                }
            };
            if need == 0 {
                break;
            }
            let got = self.dav.get_range(&self.path, pos, pos + need - 1);
            let mut b = self.inner.lock().unwrap();
            if b.gen != my_gen {
                // 期间被重置过，这批数据没用；清掉自己的忙碌标记就退出
                if b.busy_gen == Some(my_gen) {
                    b.busy_gen = None;
                }
                drop(b);
                self.cv.notify_all();
                return;
            }
            match got {
                Ok(data) if !data.is_empty() => {
                    if pos == Self::end_of(&b) {
                        b.data.extend_from_slice(&data);
                        // 顺手把头部/尾部区里「整块都在」的 1MB 落到本地块缓存，
                        // 下次（包括资源管理器问「时长」）直接读磁盘，不再联网。
                        let base = pos;
                        let seg_end = pos + data.len() as u64;
                        let first_idx = base / BLOCK;
                        let last_idx = (seg_end.saturating_sub(1)) / BLOCK;
                        for idx in first_idx..=last_idx {
                            let blk_start = idx * BLOCK;
                            let blk_end = std::cmp::min(blk_start + BLOCK, self.total);
                            let interesting = blk_start < HEAD_ZONE
                                || blk_start >= self.total.saturating_sub(TAIL_ZONE);
                            if !interesting || base > blk_start || seg_end < blk_end {
                                continue;
                            }
                            if self.blocks.get(&self.path, idx).is_some() {
                                continue;
                            }
                            let from = blk_start - b.start;
                            let to = blk_end - b.start;
                            if to <= b.data.len() as u64 {
                                let slice = b.data[from as usize..to as usize].to_vec();
                                self.blocks.put(&self.path, idx, &slice);
                            }
                        }
                    }
                    b.fails = 0;
                }
                Ok(_) => b.eof = true,
                Err(_) => {
                    b.fails += 1;
                    let fails = b.fails;
                    // 记一条，判断是网盘限速还是请求本身有问题
                    if fails == 1 {
                        crate::tray::log(&format!(
                            "流式拉取失败 pos={} 长度={} 第{}次",
                            pos, need, fails
                        ));
                    }
                    // 失败别死循环，退一步给读端一点时间
                    drop(b);
                    self.cv.notify_all();
                    std::thread::sleep(Duration::from_millis(200));
                    if let Ok(mut b2) = self.inner.lock() {
                        if b2.fails >= 3 || b2.gen != my_gen {
                            if b2.busy_gen == Some(my_gen) {
                                b2.busy_gen = None;
                            }
                            drop(b2);
                            self.cv.notify_all();
                            return;
                        }
                    }
                    continue;
                }
            }
            let done = b.eof
                || b.fails >= 3
                || Self::end_of(&b).saturating_sub(b.pos) >= STREAM_MAX;
            drop(b);
            self.cv.notify_all();
            if done {
                break;
            }
        }
        if let Ok(mut b) = self.inner.lock() {
            if b.busy_gen == Some(my_gen) {
                b.busy_gen = None;
            }
        }
        self.cv.notify_all();
    }
}
/// 慢操作记录：任何一次超过 3 秒的文件系统回调都写一行 tray.log。
/// 卡顿再来时能直接从日志看出是哪一类操作、卡在哪条路径，
/// 不用再靠猜。用毫秒时间戳，且只在首次超阈值时打印，避免刷屏。
fn note_slow(op: &str, path: &str, started: Instant) {
    const SLOW: Duration = Duration::from_secs(3);
    let cost = started.elapsed();
    if cost >= SLOW {
        crate::tray::log(&format!(
            "慢操作 {:>14} {:>6}ms  {}",
            op,
            cost.as_millis(),
            if path.is_empty() { "/" } else { path }
        ));
    }
}

pub struct Handle {
    /// 远端路径。重命名成功后要跟着改，否则后续写回会落到老路径上
    pub path: std::sync::Mutex<String>,
    pub is_dir: bool,
    pub file: Option<Mutex<File>>,
    pub info: Mutex<FileInfo>,
    pub dirty: AtomicBool,
    pub delete_on_close: AtomicBool,
    /// 大文件走流式读取，此时没有本地缓存文件
    pub stream: Option<Arc<StreamState>>,
}

impl Handle {
    fn new(path: &str, is_dir: bool, modified: Option<u64>) -> Self {
        let mut info = FileInfo::default();
        info.file_attributes = if is_dir {
            FILE_ATTRIBUTE_DIRECTORY
        } else {
            FILE_ATTRIBUTE_NORMAL
        };
        // 远端给了时间戳就用远端的，没给才回落到当前时间
        let stamp = modified.map(unix_to_filetime).unwrap_or_else(now_filetime);
        info.creation_time = stamp;
        info.last_write_time = stamp;
        info.last_access_time = stamp;
        info.change_time = stamp;
        Self {
            path: std::sync::Mutex::new(path.to_string()),
            is_dir,
            file: None,
            info: Mutex::new(info),
            dirty: AtomicBool::new(false),
            delete_on_close: AtomicBool::new(false),
            stream: None,
        }
    }
}

pub struct WebDavFs {
    cfg: MountInstance,
    dav: DavClient,
    cache: CacheMgr,
    meta: Arc<Mutex<MetaCache>>,
    /// 目录列表的本地持久化缓存（重启后不用重新 PROPFIND 才看得到内容）
    store: Arc<MetaStore>,
    /// 视频头部/尾部字节块缓存：让资源管理器的「时长」列走本地
    blocks: BlockCache,
    /// 已经预热过头/尾块的文件，避免同一目录反复抓
    warmed: Arc<Mutex<std::collections::HashSet<String>>>,
    volume: SharedVolume,
}

/// 有界目录元数据缓存：按目录 LRU + 60 秒 TTL。
/// 资源管理器打开一个目录会对每个条目单独问属性，不缓存就是几百次 PROPFIND；
/// 但缓存又不能无限长（以前是无界 HashMap），这里固定上限，淘汰最久没用的目录。
struct MetaCache {
    map: HashMap<String, (Vec<DavEntry>, Instant)>,
    order: VecDeque<String>,
    cap: usize,
}

impl MetaCache {
    fn new(cap: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            cap,
        }
    }

    fn get(&mut self, key: &str) -> Option<Vec<DavEntry>> {
        const TTL: Duration = Duration::from_secs(180);
        let fresh = self
            .map
            .get(key)
            .map(|(_, at)| at.elapsed() <= TTL)
            .unwrap_or(false);
        if !fresh {
            self.remove(key);
            return None;
        }
        let list = self.map.get(key).map(|(l, _)| l.clone())?;
        self.touch(key);
        Some(list)
    }

    fn put(&mut self, key: &str, list: Vec<DavEntry>) {
        self.map.insert(key.to_string(), (list, Instant::now()));
        self.touch(key);
        while self.map.len() > self.cap {
            match self.order.pop_front() {
                Some(old) => {
                    self.map.remove(&old);
                }
                None => break,
            }
        }
    }

    fn remove(&mut self, key: &str) {
        self.map.remove(key);
        self.order.retain(|k| k != key);
    }

    fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }

    fn touch(&mut self, key: &str) {
        self.order.retain(|k| k != key);
        self.order.push_back(key.to_string());
    }
}

/// 目录缓存容量（目录条目数），够普通网盘目录树来回浏览，又不会无限涨
const META_CACHE_DIRS: usize = 512;
/// 本地目录缓存多久算「旧」：超过就在后台刷一次（前台先用手里的旧数据）
const META_REFRESH_SECS: u64 = 300;

fn ext_of(name: &str) -> String {
    name.rsplit('.').next().unwrap_or("").to_ascii_lowercase()
}

/// 会被资源管理器读「时长」的媒体文件
fn is_media(name: &str) -> bool {
    matches!(
        ext_of(name).as_str(),
        "mkv"
            | "mp4"
            | "m4v"
            | "avi"
            | "ts"
            | "m2ts"
            | "mov"
            | "wmv"
            | "flv"
            | "rmvb"
            | "rm"
            | "mpg"
            | "mpeg"
            | "webm"
            | "iso"
            | "mp3"
            | "flac"
            | "ape"
            | "wav"
    )
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl WebDavFs {
    pub fn new(cfg: &MountInstance, volume: SharedVolume) -> Result<Self, String> {
        let dav = DavClient::from_config(cfg)?;
        let cache = CacheMgr::new(&cfg.cache_dir);
        // 元数据缓存放在缓存目录下的独立子目录，和文件缓存分开，互不影响
        let store = MetaStore::new(&std::path::Path::new(&cfg.cache_dir).join("_meta"));
        let blocks = BlockCache::new(&std::path::Path::new(&cfg.cache_dir).join("_blocks"));
        Ok(Self {
            cfg: cfg.clone(),
            dav,
            cache,
            meta: Arc::new(Mutex::new(MetaCache::new(META_CACHE_DIRS))),
            store: Arc::new(store),
            blocks,
            warmed: Arc::new(Mutex::new(std::collections::HashSet::new())),
            volume,
        })
    }

    /// 给空闲探活线程用的客户端句柄（和挂载共用连接池与重连状态）
    pub fn dav_handle(&self) -> DavClient {
        self.dav.clone()
    }

    /// 目录缓存的可共享句柄，给后台预取线程用
    fn meta_handle(&self) -> Arc<Mutex<MetaCache>> {
        self.meta.clone()
    }

    fn get_entry(&self, path: &str) -> Result<Option<DavEntry>, FspError> {
        // 优先从父目录的列表缓存里找：资源管理器会对每个条目单独问属性，
        // 如果每次都发 PROPFIND 就会变成几百上千次网络请求，打开目录极慢。
        let parent = self.parent_of(path);
        let name = path.rsplit('/').next().unwrap_or(path);
        if let Ok(mut map) = self.meta.lock() {
            if let Some(list) = map.get(&parent) {
                if let Some(found) = list.iter().find(|e| e.name == name) {
                    return Ok(Some(found.clone()));
                }
            }
        }
        // 缓存里没有（首次访问、或目录列表已过期）：补一次父目录列表。
        // 只是一次 PROPFIND，不是每个文件一次；补完同一目录下所有属性查询都命中缓存。
        // 以前这里直接报「不存在」，结果目录列出来超过一分钟后，
        // 双击文件、播放器打开文件全部变成「找不到文件」。
        if let Ok(list) = self.list_dir(&parent) {
            if let Some(found) = list.iter().find(|e| e.name == name) {
                return Ok(Some(found.clone()));
            }
        }
        Err(FspError::WIN32(2))
    }

    fn list_dir(&self, path: &str) -> Result<Vec<DavEntry>, FspError> {
        if let Ok(mut map) = self.meta.lock() {
            if let Some(cached) = map.get(path) {
                return Ok(cached);
            }
        }
        // 内存里没有：先看本地落盘的上一份，立刻能显示名称/大小/日期，
        // 然后在后台做一次增量刷新，下次进来就是新的（断网也不影响浏览）。
        if let Some((cached, saved)) = self.store.load(&self.cfg.id, path) {
            if let Ok(mut map) = self.meta.lock() {
                map.put(path, cached.clone());
            }
            if now_secs().saturating_sub(saved) > META_REFRESH_SECS {
                self.refresh_dir_async(path.to_string());
            }
            return Ok(cached);
        }
        let entries = self.fetch_dir(path)?;
        Ok(entries)
    }

    /// 预热视频头/尾块：打开一个目录后，后台把这些文件的第 0 块（以及 mp4 的最后一块）
    /// 抓下来存本地。资源管理器问「时长」时读的就是这些字节，命中后不再联网。
    fn warm_media(&self, entries: &[DavEntry]) {
        let vids: Vec<(String, u64, bool)> = entries
            .iter()
            .filter(|e| !e.is_dir && e.size > 256 * 1024 && is_media(&e.name))
            .take(100)
            .map(|e| (e.path.clone(), e.size, ext_of(&e.name) == "mp4"))
            .collect();
        if vids.is_empty() {
            return;
        }
        let dav = self.dav.clone();
        let blocks = self.blocks.clone();
        let done = self.warmed.clone();
        std::thread::spawn(move || {
            for (path, size, mp4) in vids {
                if let Ok(mut d) = done.lock() {
                    if !d.insert(path.clone()) {
                        continue;
                    }
                }
                let mut idxs = vec![0u64];
                let last = size.saturating_sub(1) / BLOCK;
                if mp4 && last > 0 {
                    idxs.push(last);
                }
                for idx in idxs {
                    if blocks.get(&path, idx).is_some() {
                        continue;
                    }
                    let start = idx * BLOCK;
                    if start >= size {
                        continue;
                    }
                    let end = std::cmp::min(start + BLOCK, size) - 1;
                    if let Ok(data) = dav.get_range(&path, start, end) {
                        blocks.put(&path, idx, &data);
                    }
                }
            }
        });
    }

    /// 真正发 PROPFIND 并把结果写进内存与本地缓存
    fn fetch_dir(&self, path: &str) -> Result<Vec<DavEntry>, FspError> {
        let mut entries = self
            .dav
            .propfind(path, "1")
            .map_err(|_| FspError::WIN32(2))?;
        entries.retain(|e| e.path != path);
        if let Ok(mut map) = self.meta.lock() {
            map.put(path, entries.clone());
        }
        self.store.save(&self.cfg.id, path, &entries);
        self.warm_media(&entries);
        Ok(entries)
    }

    /// 后台增量刷新一个目录：网络慢/失败都不影响已经显示的内容
    fn refresh_dir_async(&self, path: String) {
        let dav = self.dav.clone();
        let meta = self.meta.clone();
        let store = self.store.clone();
        let mount = self.cfg.id.clone();
        std::thread::spawn(move || {
            let Ok(mut entries) = dav.propfind(&path, "1") else {
                return;
            };
            entries.retain(|e| e.path != path);
            store.save(&mount, &path, &entries);
            if let Ok(mut m) = meta.lock() {
                m.put(&path, entries);
            }
        });
    }

    /// 后台预取子目录：目录里每个文件夹都提前拉一次列表，
    /// 用户点进去时直接命中缓存，不再等一次网络往返。
    fn prefetch_children(&self, parent: &str, entries: &[DavEntry]) {
        let dirs: Vec<String> = entries
            .iter()
            .filter(|e| e.is_dir)
            .take(24) // 只预取前 24 个子目录，避免后台流量失控
            .map(|e| e.path.clone())
            .collect();
        if dirs.is_empty() {
            return;
        }
        let dav = self.dav.clone();
        let meta = self.meta_handle();
        let parent_key = parent.to_string();
        std::thread::spawn(move || {
            for d in dirs {
                // 已有缓存就跳过
                if let Ok(mut m) = meta.lock() {
                    if m.get(&d).is_some() {
                        continue;
                    }
                }
                if let Ok(mut list) = dav.propfind(&d, "1") {
                    list.retain(|e| e.path != d);
                    if let Ok(mut m) = meta.lock() {
                        m.put(&d, list);
                    }
                }
                // 顺带让父目录保持新鲜，避免被 LRU 挤掉
                let _ = &parent_key;
            }
        });
    }

    /// 往调用方给的缓冲区里直接追加目录条目。
    /// 这是 WinFsp 推荐的写法：每次调用只装得下一部分，靠 marker（上一条的名字）
    /// 找到断点继续，装不下就停，下一次调用再来 —— 不会被截断，也不会丢条目。
    fn fill_dir(
        &self,
        context: &Handle,
        marker_name: &str,
        buffer: &mut [u8],
    ) -> FspResult<u32> {
        let dir_path = Self::path_of(context);
        let entries = self.list_dir(&dir_path)?;
        if marker_name.is_empty() || marker_name == "." || marker_name == ".." {
            // 第一次进入这个目录，顺手把子目录预取掉
            self.prefetch_children(&dir_path, &entries);
        }
        let start = if marker_name.is_empty() || marker_name == "." || marker_name == ".." {
            0
        } else {
            entries
                .iter()
                .position(|e| e.name == marker_name)
                .map(|i| i + 1)
                .unwrap_or(0)
        };
        let mut cursor = 0u32;
        for entry in &entries[start.min(entries.len())..] {
            let mut item: DirInfo<255> = DirInfo::new();
            // 名字超长（>254 字符）的条目跳过，不能让一个坏名字毁掉整个目录。
            // 注意：这里用 set_name_raw 传不带结尾 0 的名字。
            // set_name 会把 0 也算进条目长度，WinFsp 再把它当文件名长度报给上层，
            // 结果 .NET/资源管理器拿到的文件名末尾多一个空字符，Get-Item、部分播放器会直接失败。
            let wide: Vec<u16> = entry.name.encode_utf16().collect();
            if item.set_name_raw(wide.as_slice()).is_err() {
                continue;
            }
            let info = item.file_info_mut();
            info.file_attributes = if entry.is_dir {
                FILE_ATTRIBUTE_DIRECTORY
            } else {
                FILE_ATTRIBUTE_NORMAL
            };
            info.file_size = entry.size;
            info.allocation_size = entry.size;
            let stamp = entry
                .modified
                .map(unix_to_filetime)
                .unwrap_or_else(now_filetime);
            info.last_write_time = stamp;
            info.creation_time = stamp;
            info.change_time = stamp;
            info.index_number = entry.name.len() as u64 + 1;
            // 装不下就停，剩下的交给下一次调用
            if !item.append_to_buffer(buffer, &mut cursor) {
                break;
            }
        }
        // 收尾，表示这一批已经结束
        DirInfo::<255>::finalize_buffer(buffer, &mut cursor);
        Ok(cursor)
    }

    fn open_handle(
        &self,
        path: &str,
        is_dir: bool,
        remote_size: u64,
        modified: Option<u64>,
    ) -> FspResult<Handle> {
        let mut handle = Handle::new(path, is_dir, modified);
        if is_dir {
            // 目录条目等到 read_directory 第一批再填，open 阶段不碰目录缓冲
        } else if let Some(p) = self.cache.get(path) {
            // 已有缓存：直接用本地副本
            let data_len = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(remote_size);
            {
                let mut info = handle.info.lock().unwrap();
                info.file_size = data_len;
                info.allocation_size = data_len;
            }
            let file = File::options()
                .read(true)
                .write(true)
                .open(&p)
                .map_err(FspError::from)?;
            handle.file = Some(Mutex::new(file));
        } else if remote_size > STREAM_THRESHOLD {
            // 大文件：不下载整文件，按需分块读取（视频/电影可流畅播放）
            {
                let mut info = handle.info.lock().unwrap();
                info.file_size = remote_size;
                info.allocation_size = remote_size;
            }
            handle.stream = Some(StreamState::new(
                path.to_string(),
                remote_size,
                self.dav.clone(),
                self.blocks.clone(),
            ));
        } else {
            let data = self.dav.get(path).map_err(|_| FspError::WIN32(2))?;
            let _ = self.cache.store(path, &data).map_err(|_| FspError::WIN32(5))?;
            {
                let mut info = handle.info.lock().unwrap();
                info.file_size = data.len() as u64;
                info.allocation_size = data.len() as u64;
            }
            let cache_path = self.cache.path_for(path);
            let file = File::options()
                .read(true)
                .write(true)
                .open(cache_path)
                .map_err(FspError::from)?;
            handle.file = Some(Mutex::new(file));
        }
        Ok(handle)
    }
}

impl FileSystemContext for WebDavFs {
    type FileContext = Arc<Handle>;

    fn get_security_by_name(
        &self,
        file_name: &U16CStr,
        _security_descriptor: Option<&mut [std::ffi::c_void]>,
        _resolver: impl FnOnce(&U16CStr) -> Option<FileSecurity>,
    ) -> FspResult<FileSecurity> {
        // 必须正确区分目录与文件：否则资源管理器会把目录当文件打开，
        // 直接报「目录名称无效」(ERROR_DIRECTORY)，导致整个盘浏览不了。
        let path = norm(&file_name.to_string_lossy());
        let is_dir = if path.is_empty() {
            true
        } else {
            matches!(self.get_entry(&path), Ok(Some(entry)) if entry.is_dir)
        };
        Ok(FileSecurity {
            reparse: false,
            sz_security_descriptor: 0,
            attributes: if is_dir {
                FILE_ATTRIBUTE_DIRECTORY
            } else {
                FILE_ATTRIBUTE_NORMAL
            },
        })
    }

    fn open(
        &self,
        file_name: &U16CStr,
        _create_options: u32,
        _granted_access: FILE_ACCESS_RIGHTS,
        file_info: &mut OpenFileInfo,
    ) -> FspResult<Self::FileContext> {
        let path = norm(&file_name.to_string_lossy());
        let t0 = Instant::now();
        let handle = if path.is_empty() {
            self.open_handle("", true, 0, None)?
        } else {
            match self.get_entry(&path)? {
                Some(entry) => {
                    self.open_handle(&path, entry.is_dir, entry.size, entry.modified)?
                }
                None => return Err(FspError::WIN32(2)),
            }
        };
        note_slow("open", &path, t0);
        *file_info.as_mut() = handle.info.lock().unwrap().clone();
        Ok(Arc::new(handle))
    }

    fn close(&self, _context: Self::FileContext) {}

    fn get_file_info(
        &self,
        context: &Self::FileContext,
        file_info: &mut FileInfo,
    ) -> FspResult<()> {
        *file_info = context.info.lock().unwrap().clone();
        Ok(())
    }

    fn read_directory(
        &self,
        context: &Self::FileContext,
        _pattern: Option<&U16CStr>,
        marker: winfsp::filesystem::DirMarker<'_>,
        buffer: &mut [u8],
    ) -> FspResult<u32> {
        if !context.is_dir {
            return Err(FspError::WIN32(1));
        }
        let marker_name = marker
            .inner_as_cstr()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();
        let t0 = Instant::now();
        let written = self.fill_dir(context, &marker_name, buffer)?;
        note_slow("read_directory", &Self::path_of(context), t0);
        Ok(written)
    }

    fn get_volume_info(&self, out: &mut VolumeInfo) -> FspResult<()> {
        // 容量取自后台异步刷新出来的配额快照（每 60 秒一次），
        // 挂在这条路径上不做任何网络请求，也就不会拖慢资源管理器。
        let stats = self
            .volume
            .lock()
            .map(|s| *s)
            .unwrap_or(VolumeStats {
                total: 0,
                free: 0,
                used: 0,
                source: VolumeSource::Cache,
            });
        if stats.source == VolumeSource::Quota {
            out.total_size = stats.total;
            out.free_size = stats.free;
        } else {
            // 服务端不给配额（123pan 的 PROPFIND 不支持 RFC 4331，直接 404）。
            // 这里绝不能报 0：资源管理器会显示「共 0 字节、可用 0 字节」，
            // 往盘里复制文件时 Windows 一算可用空间就判「磁盘空间不足」直接拒绝。
            // 给个足够大的估算值让写入能开始，真实上限由服务端在写入时把关。
            const FALLBACK_TOTAL: u64 = 100 * 1024 * 1024 * 1024 * 1024; // 100 TB
            out.total_size = FALLBACK_TOTAL;
            out.free_size = FALLBACK_TOTAL.saturating_sub(stats.used);
        }
        out.set_volume_label(&self.cfg.name);
        Ok(())
    }

    fn read(&self, context: &Self::FileContext, buffer: &mut [u8], offset: u64) -> FspResult<u32> {
        if let Some(stream) = &context.stream {
            let t0 = Instant::now();
            let r = stream.read(buffer, offset);
            // 流式读取只在真的慢时记一条，播放卡顿可以直接对上时间点
            note_slow("read(stream)", &Self::path_of(context), t0);
            return r;
        }
        let Some(file) = &context.file else {
            return Err(FspError::WIN32(1));
        };
        let mut file = file.lock().unwrap();
        file.seek(SeekFrom::Start(offset)).map_err(FspError::from)?;
        let n = file.read(buffer).map_err(FspError::from)?;
        Ok(n as u32)
    }

    fn write(
        &self,
        context: &Self::FileContext,
        buffer: &[u8],
        offset: u64,
        _write_to_eof: bool,
        _constrained_io: bool,
        file_info: &mut FileInfo,
    ) -> FspResult<u32> {
        // 流式打开的大文件只读，避免为了单块写入把整文件回传
        if context.stream.is_some() {
            return Err(FspError::WIN32(5));
        }
        let Some(file) = &context.file else {
            return Err(FspError::WIN32(1));
        };
        let mut file = file.lock().unwrap();
        file.seek(SeekFrom::Start(offset)).map_err(FspError::from)?;
        file.write_all(buffer).map_err(FspError::from)?;
        let n = buffer.len() as u32;
        context.dirty.store(true, Ordering::SeqCst);
        let new_size = offset + n as u64;
        {
            let mut info = context.info.lock().unwrap();
            if new_size > info.file_size {
                info.file_size = new_size;
                info.allocation_size = new_size;
            }
            *file_info = info.clone();
        }
        Ok(n)
    }

    fn create(
        &self,
        file_name: &U16CStr,
        create_options: u32,
        _granted_access: FILE_ACCESS_RIGHTS,
        _file_attributes: FILE_FLAGS_AND_ATTRIBUTES,
        _security_descriptor: Option<&[std::ffi::c_void]>,
        _allocation_size: u64,
        _extra_buffer: Option<&[u8]>,
        _extra_is_reparse: bool,
        file_info: &mut OpenFileInfo,
    ) -> FspResult<Self::FileContext> {
        let path = norm(&file_name.to_string_lossy());
        let is_dir = create_options & FILE_DIRECTORY_FILE != 0;
        if is_dir {
            self.dav.mkcol(&path).map_err(|_| FspError::WIN32(5))?;
        } else {
            self.dav.put(&path, &[]).map_err(|_| FspError::WIN32(5))?;
        }
        // 新建完立刻让父目录缓存失效，资源管理器下一次刷新就能看到这个文件
        self.invalidate_dir(&self.parent_of(&path));
        let handle = self.open_handle(&path, is_dir, 0, None)?;
        *file_info.as_mut() = handle.info.lock().unwrap().clone();
        Ok(Arc::new(handle))
    }

    fn cleanup(&self, context: &Self::FileContext, _file_name: Option<&U16CStr>, flags: u32) {
        let path = Self::path_of(context);
        // FspCleanupDelete = 0x01：资源管理器按 Delete 键时通常走这里（FILE_FLAG_DELETE_ON_CLOSE），
        // 不一定先调 set_delete —— 只看 delete_on_close 会漏掉绝大多数删除请求
        const FSP_CLEANUP_DELETE: u32 = 0x01;
        if context.delete_on_close.load(Ordering::SeqCst) || flags & FSP_CLEANUP_DELETE != 0 {
            if let Err(e) = self.dav.delete(&path) {
                crate::tray::log(&format!("DELETE 失败 {}: {}", path, e));
            }
            if let Ok(mut map) = self.meta.lock() {
                map.clear();
            }
            self.invalidate_dir(&self.parent_of(&path));
        }
        if context.dirty.load(Ordering::SeqCst) {
            let cache_path = self.cache.path_for(&path);
            match std::fs::metadata(&cache_path) {
                Ok(meta) => {
                    let total = meta.len();
                    let name = Self::path_of(context);
                    let name = name.rsplit('/').next().unwrap_or(&name).to_string();
                    let task_id = crate::upload::global().begin(&name, &self.cfg.name, total);

                    let offset = load_upload_offset(&self.cfg.cache_dir, &path);
                    if offset > 0 && offset < total {
                        crate::upload::global().seek(task_id, offset);
                    }

                    // 节流写断点：每 8 MB 记一次，避免每块都落盘
                    const SAVE_EVERY: u64 = 8 * 1024 * 1024;
                    let cache_dir = self.cfg.cache_dir.clone();
                    let save_path = path.clone();
                    let dav = self.dav.clone();
                    let file_path = cache_path.clone();
                    let result = dav.put_stream_safe(&path, &file_path, total, offset, move |sent| {
                        crate::upload::global().progress(task_id, sent);
                        if sent % SAVE_EVERY < 256 * 1024 {
                            save_upload_offset(&cache_dir, &save_path, sent);
                        }
                    });

                    let short_name = path.rsplit('/').next().unwrap_or(&path);
                    match result {
                        Ok(resumed) => {
                            clear_upload_offset(&self.cfg.cache_dir, &path);
                            crate::upload::global().finish(task_id, Ok(()));
                            crate::tray::log(&format!(
                                "上传完成 {}（{}，{}）",
                                path,
                                human_size(total),
                                if resumed { "断点续传" } else { "完整上传" }
                            ));
                            crate::tray::notify(
                                "上传完成",
                                &format!("{}（{}）", short_name, human_size(total)),
                                false,
                            );
                        }
                        Err(e) => {
                            crate::upload::global().finish(task_id, Err(e.clone()));
                            crate::tray::log(&format!("上传失败 {}: {}", path, e));
                            crate::tray::notify("上传失败", &format!("{}：{}", short_name, e), true);
                        }
                    }
                }
                Err(e) => {
                    crate::tray::log(&format!("上传失败 {}：读不到本地缓存: {}", path, e));
                }
            }
            context.dirty.store(false, Ordering::SeqCst);
        }
    }

    /// 重命名 / 移动：直接发 MOVE，不把文件拉下来再传一遍。
    /// WinFsp 传进来的 `new_file_name` 是完整路径（跟 create 一样）。
    fn rename(
        &self,
        context: &Self::FileContext,
        _file_name: &U16CStr,
        new_file_name: &U16CStr,
        replace_if_exists: bool,
    ) -> FspResult<()> {
        let from = Self::path_of(context);
        let to = norm(&new_file_name.to_string_lossy());
        if from.is_empty() || to.is_empty() || from == to {
            return Ok(());
        }
        // 还有没落盘的修改：先按老路径写回去，再改名，避免丢内容
        if context.dirty.load(Ordering::SeqCst) {
            if let Ok(data) = std::fs::read(self.cache.path_for(&from)) {
                self.dav.put(&from, &data).map_err(|_| FspError::WIN32(5))?;
            }
            context.dirty.store(false, Ordering::SeqCst);
        }
        match self.dav.move_to(&from, &to, replace_if_exists) {
            Ok(()) => {}
            Err(e) => {
                crate::tray::log(&format!("MOVE 失败（{} → {}）：{}", from, to, e));
                // 有些网盘（123 盘等）不实现 MOVE，只给 405/501/403。
                // 小文件退回「下载再上传再删旧」，大文件直接报错，别偷偷搬几个 G
                let size = context.info.lock().map(|i| i.file_size).unwrap_or(0);
                const MAX_FALLBACK: u64 = 32 * 1024 * 1024;
                if context.is_dir || size > MAX_FALLBACK {
                    return Err(FspError::WIN32(5));
                }
                let data = self.dav.get(&from).map_err(|_| FspError::WIN32(5))?;
                self.dav.put(&to, &data).map_err(|_| FspError::WIN32(5))?;
                self.dav.delete(&from).map_err(|_| FspError::WIN32(5))?;
                crate::tray::log(&format!("改走下载+上传成功（{} → {}）", from, to));
            }
        }
        // 缓存文件跟着改名，重命名后立刻打开不用重新下载
        self.cache.rename_key(&from, &to);
        // 句柄改到新路径上：之后写回、删除都落在正确的位置
        if let Ok(mut p) = context.path.lock() {
            *p = to.clone();
        }
        self.invalidate_dir(&self.parent_of(&from));
        self.invalidate_dir(&self.parent_of(&to));
        Ok(())
    }

    fn set_delete(
        &self,
        context: &Self::FileContext,
        _file_name: &U16CStr,
        delete_file: bool,
    ) -> FspResult<()> {
        context.delete_on_close.store(delete_file, Ordering::SeqCst);
        Ok(())
    }
}

impl WebDavFs {
    /// 取句柄当前路径（重命名之后会变），锁失败时给空串让调用方按错误处理
    fn path_of(context: &Handle) -> String {
        context
            .path
            .lock()
            .map(|p| p.clone())
            .unwrap_or_default()
    }

    /// 让某个目录的列表缓存立即失效（内存 + 落盘两份都要清）。
    /// 新建、改名、删除之后调用，否则资源管理器要等 300 秒刷新才看得到变化。
    fn invalidate_dir(&self, path: &str) {
        if let Ok(mut map) = self.meta.lock() {
            map.remove(path);
        }
        self.store.forget(&self.cfg.id, path);
    }

    fn parent_of(&self, path: &str) -> String {
        match path.rfind('/') {
            Some(i) => path[..i].to_string(),
            None => String::new(),
        }
    }
}

/// WinFsp 卷在资源管理器里算「固定磁盘」，Windows 默认一律画硬盘图标，
/// 跟别的不一样。这里按盘符写一条图标覆盖项，卸载时删掉。
///
/// 两个坑（实测）：
/// 1. 必须写 HKLM，HKCU 下同一个键在这台 Win11 上完全不生效（写了也没用）。
///    exe 的 manifest 是 requireAdministrator，能写 HKLM。
/// 2. 值必须是带引号的 ico 路径，如 `"C:\x\WebDavMount.ico",0`；
///    用 exe 且不带引号时路径被空格截断，资源管理器直接画成白纸图标。
#[cfg(windows)]
fn set_drive_icon(drive: char, icon: Option<&str>) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let base = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\DriveIcons";
    let key = format!(r"{}\{}\DefaultIcon", base, drive);
    match icon {
        Some(path) => {
            let _ = std::process::Command::new("reg")
                .args(["add", &key, "/ve", "/t", "REG_SZ", "/d", path, "/f"])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
        }
        None => {
            let _ = std::process::Command::new("reg")
                .args(["delete", &key, "/f"])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
            let _ = std::process::Command::new("reg")
                .args(["delete", &format!(r"{}\{}", base, drive), "/f"])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
        }
    }
    refresh_shell_icons();
}

/// 让资源管理器立刻重读图标缓存，否则改了注册表也得等重启才变色
#[cfg(windows)]
fn refresh_shell_icons() {
    #[link(name = "shell32")]
    extern "system" {
        fn SHChangeNotify(event: i32, flags: u32, item1: *const u8, item2: *const u8);
    }
    const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
    const SHCNF_IDLIST: u32 = 0x0000;
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
}

#[cfg(not(windows))]
fn set_drive_icon(_drive: char, _icon: Option<&str>) {}

pub struct Mounted {
    pub host: FileSystemHost<'static>,
    pub _init: FspInit,
    pub drive: char,
    pub volume: SharedVolume,
    /// 空闲探活 / 断线重连用
    pub dav: DavClient,
}

pub fn start_instance(cfg: &MountInstance) -> Result<Mounted, String> {    let drive = if cfg.auto_drive {
        crate::config::available_drives()
            .first()
            .copied()
            .ok_or_else(|| "没有可用盘符".to_string())?
    } else {
        cfg.drive_letter
    };
    let init = winfsp::winfsp_init().map_err(|e| format!("WinFsp 初始化失败: {:?}", e))?;
    let mut volume_params = VolumeParams::default();
    volume_params.filesystem_name("WebDAV");
    let mut params = FileSystemParams::default_params(volume_params);
    // Fine：命名空间操作走读写锁，文件 I/O 不受全局锁约束。
    // 之前用 Coarse（全部操作一把互斥锁），一个慢的网络读就能把
    // 资源管理器所有请求堵在后面，表现出来就是「未响应」。
    params.guard_strategy = OperationGuardStrategy::Fine;

    let volume = Arc::new(Mutex::new(detect_volume(cfg)));
    let fs = WebDavFs::new(cfg, volume.clone())?;
    let dav = fs.dav_handle();
    let mut host = FileSystemHost::new_with_options(params, fs)
        .map_err(|e| format!("创建文件系统失败: 错误码 0x{:08X}", e.code().0))?;
    host.mount(format!("{}:", drive))
        .map_err(|e| format!("挂载盘符失败: 错误码 0x{:08X}", e.code().0))?;
    host.start()
        .map_err(|e| format!("启动文件系统失败: 错误码 0x{:08X}", e.code().0))?;
    // 挂载成功后再设图标，避免挂载失败还留下一堆注册表垃圾
    let icon = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("WebDavMount.ico")))
        .map(|p| format!("\"{}\",0", p.display()));
    set_drive_icon(drive, icon.as_deref());
    Ok(Mounted {
        host,
        _init: init,
        drive,
        volume,
        dav,
    })
}

pub fn stop_instance(mounted: &mut Mounted) {
    mounted.host.stop();
    mounted.host.unmount();
    set_drive_icon(mounted.drive, None);
}

