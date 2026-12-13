use super::{Device, Format, Layout, Ring};
use anyhow::{bail, ensure, Result};
use std::{
    ffi::c_void as Void,
    ptr::null_mut,
    sync::{
        atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering::SeqCst},
        Arc,
    },
};
use windows::{
    core::{GUID, HRESULT, HSTRING},
    Win32::System::Com::CLSIDFromString,
};
use winreg::{enums::*, RegKey};

pub fn enumerate(out: &mut Vec<Device>) {
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let Ok(reg) = RegKey::predef(root)
            .open_subkey_with_flags(r"SOFTWARE\ASIO", KEY_READ | KEY_WOW64_64KEY)
        else {
            continue;
        };
        for name in reg.enum_keys().flatten() {
            let Ok(sub) = reg.open_subkey(&name) else {
                continue;
            };
            if let Ok(id) = sub.get_value::<String, _>("CLSID") {
                let key = format!("2:{id}");
                if out.iter().any(|d| d.key.eq_ignore_ascii_case(&key)) {
                    continue;
                }
                let label: String = sub.get_value("Description").unwrap_or(name);
                out.push(Device {
                    name: format!("ASIO · {label}"),
                    key,
                })
            }
        }
    }
}

// Windows x64 IASIO COM ABI. Unused slots still occupy a pointer in the vtable.
type Driver = *mut *const Table;
type Method = unsafe extern "system" fn(Driver) -> i32;
type Pair = unsafe extern "system" fn(Driver, *mut i32, *mut i32) -> i32;
#[repr(C)]
struct Table {
    unknown: [usize; 2],
    release: Method,
    init: unsafe extern "system" fn(Driver, isize) -> i32,
    description: [usize; 3],
    start: Method,
    stop: Method,
    channels: Pair,
    latencies: Pair,
    sizes: unsafe extern "system" fn(Driver, *mut i32, *mut i32, *mut i32, *mut i32) -> i32,
    can: unsafe extern "system" fn(Driver, f64) -> i32,
    rate: unsafe extern "system" fn(Driver, *mut f64) -> i32,
    set: unsafe extern "system" fn(Driver, f64) -> i32,
    clocks: [usize; 3],
    info: unsafe extern "system" fn(Driver, *mut Channel) -> i32,
    create: unsafe extern "system" fn(Driver, *mut Buffer, i32, i32, *mut Callbacks) -> i32,
    dispose: Method,
    other: [usize; 2],
    ready: Method,
}
#[link(name = "ole32")]
extern "system" {
    fn CoCreateInstance(
        class: *const GUID,
        outer: *mut Void,
        context: u32,
        iid: *const GUID,
        ptr: *mut Driver,
    ) -> HRESULT;
}
#[derive(Default)]
#[repr(C)]
struct Channel {
    channel: i32,
    input: i32,
    active: i32,
    group: i32,
    kind: i32,
    name: [u8; 32],
}
#[repr(C)]
struct Buffer {
    input: i32,
    channel: i32,
    ptr: [*mut u8; 2],
}
#[repr(C)]
struct Callbacks {
    switch: extern "C" fn(i32, i32),
    rate: extern "C" fn(f64),
    message: extern "C" fn(i32, i32, *mut Void, *mut f64) -> i32,
    time: extern "C" fn(*mut Void, i32, i32) -> *mut Void,
}
fn layout(t: i32) -> Result<Layout> {
    ensure!((0..32).contains(&t), "ASIO 不支持 DSD");
    let (bytes, bits, float) = match t % 16 {
        0 => (2, 16, false),
        1 => (3, 24, false),
        2 => (4, 32, false),
        3 => (4, 32, true),
        4 => (8, 64, true),
        i @ 8..=11 => (4, [16, 18, 20, 24][i as usize - 8], false),
        _ => bail!("ASIO 未知采样格式 {t}"),
    };
    Ok(Layout {
        bytes,
        bits,
        float,
        big: t < 16,
    })
}
fn check(code: i32) -> Result<()> {
    ensure!(matches!(code, 0 | 0x3f4847a0), "ASIO 驱动返回错误 {code}");
    Ok(())
}
struct Render {
    ring: Arc<Ring>,
    buffers: Vec<Buffer>,
    formats: Vec<Layout>,
    n: usize,
    driver: Driver,
    ready: bool,
}
static ACTIVE: AtomicPtr<Render> = AtomicPtr::new(null_mut());
static USERS: AtomicUsize = AtomicUsize::new(0);
static FAULT: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);
extern "C" fn switch(index: i32, _: i32) {
    if !matches!(index, 0 | 1) {
        return;
    }
    // Pin the context before loading ACTIVE. Drop unpublishes first and waits for readers.
    USERS.fetch_add(1, SeqCst);
    unsafe {
        if let Some(r) = ACTIVE.load(SeqCst).as_ref() {
            r.ring.render(r.n, |i, c, x| {
                let l = r.formats[c];
                let base = r.buffers[c].ptr[index as usize];
                l.write(
                    std::slice::from_raw_parts_mut(base.add(i * l.bytes), l.bytes),
                    x,
                )
            });
            if r.ready {
                ((**r.driver).ready)(r.driver);
            }
        }
    }
    USERS.fetch_sub(1, SeqCst);
}
extern "C" fn time(p: *mut Void, i: i32, d: i32) -> *mut Void {
    switch(i, d);
    p
}
extern "C" fn rate(_: f64) {
    FAULT.store(true, SeqCst)
}
extern "C" fn message(s: i32, v: i32, _: *mut Void, _: *mut f64) -> i32 {
    match s {
        1 => matches!(v, 2 | 3 | 5 | 6 | 7) as i32,
        2 => 2,
        3 | 5 | 6 => {
            FAULT.store(true, SeqCst);
            1
        }
        7 => 1,
        _ => 0,
    }
}
pub struct Stream {
    driver: Driver,
    created: bool,
    started: bool,
    _callbacks: Box<Callbacks>,
    ctx: Box<Render>,
    pub latency: f64,
}
impl Stream {
    pub fn fault(&self) -> bool {
        FAULT.load(SeqCst)
    }
    pub fn open(id: &str, f: Format, ring: Arc<Ring>, hwnd: isize) -> Result<Self> {
        unsafe {
            let cls = CLSIDFromString(&HSTRING::from(id))?;
            ensure!(!BUSY.swap(true, SeqCst), "ASIO 输出已占用");
            let mut a = Self {
                driver: null_mut(),
                created: false,
                started: false,
                _callbacks: Box::new(Callbacks {
                    switch,
                    rate,
                    message,
                    time,
                }),
                ctx: Box::new(Render {
                    ring,
                    buffers: vec![],
                    formats: vec![],
                    n: 0,
                    driver: null_mut(),
                    ready: false,
                }),
                latency: 0.,
            };
            CoCreateInstance(&cls, null_mut(), 1, &cls, &mut a.driver).ok()?;
            let d = a.driver;
            ensure!(!d.is_null(), "ASIO 初始化失败");
            let t = &**d;
            ensure!((t.init)(d, hwnd) != 0, "无法初始化 ASIO 设备");
            let (mut input, mut output) = (0, 0);
            check((t.channels)(d, &mut input, &mut output))?;
            ensure!(output >= f.channels as i32, "ASIO 输出声道不足");
            check((t.can)(d, f.rate as f64))?;
            check((t.set)(d, f.rate as f64))?;
            let mut actual = 0.;
            check((t.rate)(d, &mut actual))?;
            ensure!((actual - f.rate as f64).abs() < 0.1, "驱动采样率与音源不符");
            let (mut min, mut max, mut n, mut step) = (0, 0, 0, 0);
            check((t.sizes)(d, &mut min, &mut max, &mut n, &mut step))?;
            ensure!(
                (1..=65536).contains(&n) && n >= min && n <= max,
                "无效 ASIO 缓冲区"
            );
            a.ctx.n = n as usize;
            a.ctx.driver = d;
            for channel in 0..f.channels as i32 {
                let mut info = Channel {
                    channel,
                    ..Default::default()
                };
                check((t.info)(d, &mut info))?;
                a.ctx.formats.push(layout(info.kind)?);
                a.ctx.buffers.push(Buffer {
                    input: 0,
                    channel,
                    ptr: [null_mut(); 2],
                });
            }
            check((t.create)(
                d,
                a.ctx.buffers.as_mut_ptr(),
                f.channels as i32,
                n,
                &mut *a._callbacks,
            ))?;
            a.created = true;
            for (b, l) in a.ctx.buffers.iter().zip(&a.ctx.formats) {
                for ptr in b.ptr {
                    ensure!(!ptr.is_null(), "无效 ASIO 指针");
                    ptr.write_bytes(0, l.bytes * n as usize)
                }
            }
            let mut latency = 0;
            (t.latencies)(d, &mut input, &mut latency);
            a.latency = latency.max(n) as f64 / f.rate as f64;
            a.ctx.ready = check((t.ready)(d)).is_ok();
            FAULT.store(false, SeqCst);
            ACTIVE.store(&mut *a.ctx, SeqCst);
            check((t.start)(d))?;
            a.started = true;
            Ok(a)
        }
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            let d = self.driver;
            ACTIVE.store(null_mut(), SeqCst);
            if !d.is_null() {
                let t = &**d;
                if self.started {
                    (t.stop)(d);
                }
                while USERS.load(SeqCst) > 0 {
                    std::thread::yield_now()
                }
                if self.created {
                    (t.dispose)(d);
                }
                (t.release)(d);
            }
            BUSY.store(false, SeqCst)
        }
    }
}
