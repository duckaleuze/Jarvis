//! Per-application network accounting (used only by the root helper).
//!
//! Two tiny eBPF programs on the root cgroup add the length of every IP packet
//! to a counter keyed by the cgroup owning the socket. This covers TCP, UDP
//! and QUIC exactly, with no packet capture. Loopback traffic is skipped.
//! Everything is attached through BPF links, so the kernel removes it as soon
//! as the helper exits, however it exits.

use std::os::fd::RawFd;

const MAP_CREATE: i32 = 0;
const MAP_LOOKUP: i32 = 1;
const MAP_NEXT: i32 = 4;
const PROG_LOAD: i32 = 5;
const LINK_CREATE: i32 = 28;
const MAP_LRU_HASH: u32 = 9;
const PROG_CGROUP_SKB: u32 = 8;

unsafe fn bpf(cmd: i32, attr: &mut [u64; 16]) -> i32 {
    libc::syscall(libc::SYS_bpf, cmd, attr.as_mut_ptr(), 128) as i32
}

fn insn(op: u8, dst: u8, src: u8, off: i16, imm: i32) -> u64 {
    op as u64 | (dst as u64) << 8 | (src as u64) << 12 | (off as u16 as u64) << 16 | (imm as u32 as u64) << 32
}

fn program(map: RawFd, value_off: i16) -> Vec<u64> {
    let ld_map = |v: &mut Vec<u64>| {
        v.push(insn(0x18, 1, 1, 0, map)); // r1 = map
        v.push(0);
    };
    let mut p = vec![
        insn(0x61, 7, 1, 0, 0),   // r7 = skb->len
        insn(0x61, 2, 1, 40, 0),  // r2 = skb->ifindex
        insn(0x15, 2, 0, 24, 1),  // if loopback goto out
        insn(0x85, 0, 0, 0, 79),  // r0 = bpf_skb_cgroup_id(skb)
        insn(0x7b, 10, 0, -8, 0), // key = r0
    ];
    ld_map(&mut p);
    p.extend([
        insn(0xbf, 2, 10, 0, 0),
        insn(0x07, 2, 0, 0, -8),
        insn(0x85, 0, 0, 0, 1),   // lookup
        insn(0x55, 0, 0, 14, 0),  // found: goto add
        insn(0x7a, 10, 0, -24, 0),
        insn(0x7a, 10, 0, -16, 0),
    ]);
    ld_map(&mut p);
    p.extend([
        insn(0xbf, 2, 10, 0, 0),
        insn(0x07, 2, 0, 0, -8),
        insn(0xbf, 3, 10, 0, 0),
        insn(0x07, 3, 0, 0, -24),
        insn(0xb7, 4, 0, 0, 1),   // BPF_NOEXIST
        insn(0x85, 0, 0, 0, 2),   // insert zeroes
    ]);
    ld_map(&mut p);
    p.extend([
        insn(0xbf, 2, 10, 0, 0),
        insn(0x07, 2, 0, 0, -8),
        insn(0x85, 0, 0, 0, 1),   // lookup again
        insn(0x15, 0, 0, 1, 0),   // still nothing: goto out
        insn(0xdb, 0, 7, value_off, 0), // add: atomic *(r0+off) += r7
        insn(0xb7, 0, 0, 0, 1),   // out: allow the packet
        insn(0x95, 0, 0, 0, 0),
    ]);
    // Resolve the two forward jumps from the final layout.
    let add = p.len() - 3;
    let out = p.len() - 2;
    p[2] = insn(0x15, 2, 0, (out - 3) as i16, 1);
    p[10] = insn(0x55, 0, 0, (add - 11) as i16, 0);
    p
}

pub struct NetCounters {
    map: RawFd,
}

impl NetCounters {
    pub fn attach() -> Result<Self, String> {
        let err = |w: &str| format!("{w}: {}", std::io::Error::last_os_error());
        unsafe {
            let mut a = [0u64; 16];
            a[0] = MAP_LRU_HASH as u64 | 8 << 32; // type, key size
            a[1] = 16 | 8192 << 32; // value size, max entries
            let map = bpf(MAP_CREATE, &mut a);
            if map < 0 {
                return Err(err("map"));
            }
            let cg = libc::open(c"/sys/fs/cgroup".as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC);
            if cg < 0 {
                return Err(err("cgroup"));
            }
            // Attach types: 0 = ingress, 1 = egress.
            for at in 0..2u64 {
                let prog = program(map, at as i16 * 8);
                let lic = c"GPL";
                let mut a = [0u64; 16];
                a[0] = PROG_CGROUP_SKB as u64 | (prog.len() as u64) << 32;
                a[1] = prog.as_ptr() as u64;
                a[2] = lic.as_ptr() as u64;
                a[8] = at << 32; // expected_attach_type at byte 68
                let fd = bpf(PROG_LOAD, &mut a);
                if fd < 0 {
                    return Err(err("load"));
                }
                let mut a = [0u64; 16];
                a[0] = fd as u64 | (cg as u64) << 32;
                a[1] = at;
                if bpf(LINK_CREATE, &mut a) < 0 {
                    return Err(err("attach"));
                }
            }
            libc::close(cg);
            Ok(Self { map })
        }
    }

    /// (cgroup id, bytes received, bytes sent) since attaching.
    pub fn read(&self) -> Vec<(u64, u64, u64)> {
        let mut out = Vec::new();
        let (mut key, mut next, mut val) = (0u64, 0u64, [0u64; 2]);
        let mut first = true;
        unsafe {
            while out.len() < 8192 {
                let mut a = [0u64; 16];
                a[0] = self.map as u64;
                a[1] = if first { 0 } else { &key as *const _ as u64 };
                a[2] = &mut next as *mut _ as u64;
                if bpf(MAP_NEXT, &mut a) != 0 {
                    break;
                }
                first = false;
                key = next;
                let mut a = [0u64; 16];
                a[0] = self.map as u64;
                a[1] = &key as *const _ as u64;
                a[2] = val.as_mut_ptr() as u64;
                if bpf(MAP_LOOKUP, &mut a) == 0 {
                    out.push((key, val[0], val[1]));
                }
            }
        }
        out
    }
}
