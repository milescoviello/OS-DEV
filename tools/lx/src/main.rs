#![allow(clippy::exit)]

mod calls;
mod faults;
mod files;
mod hardware;
mod linux;
mod memory;
mod network;
mod processes;
mod report;
mod signals;
mod waits;

type Probe = fn(&[String]) -> i32;

macro_rules! probes {
    ($($part:ident: $($name:ident)*;)*) => { &[$($((stringify!($name), $part::$name)),*),*] };
}

const PROBES: &[(&str, Probe)] = probes! {
    memory: lxmmap lxnone lxvmagap lxcage lxzero lxmadv lxcowprot lxcow lxpriv lxanon lxshcow lxmemfd lxfmap lxmapcmp lxwrite lxshfile lxpages lxlarge;
    processes: lxsigctx lxsig lxtsig lxstress lxtls lxtlsmany lxthread lxstack lxlock lxranges lxblocked lxwait lxcontrols lxfutex lxtime lxbox lxtrace lxstart lxexec lxusers lxqueued lxkeyed lxusage lxshare;
    files: lxfileio lxtimes lxattributes lxvolatile lxcwd lxlongname lxnbpipe lxpollout lxnread lxpty lxjobs lxsockopt lxbind lxip6 lxmarks lxmsg lxscm lxselect lxepoll lxevents lxasync lxsplice lxmount lxlinks lxlocal lxrecv lxanswers lxmany lxwaiting lxwatch lxcold lxbusydisk lxrestart lxdisk lxloop;
    calls: lxcalls lxedges lxfilter;
    hardware: lxisa lxfault lxrelo lxwlraw lxwlcard lxdrm lxnvdrm lxsound lxusb lxi915 lxkvm;
    network: lxtcp lxif lxnetlink lxport lxinet lxgai lxdns;
};

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let probe = arguments.first().and_then(|name| PROBES.iter().find(|(known, _)| known == name));
    let Some((_, run)) = probe else {
        println!("usage: lxprobes NAME [ARGUMENT...], with one of these names:");
        PROBES.iter().for_each(|(name, _)| println!("  {name}"));
        std::process::exit(2)
    };
    std::process::exit(run(&arguments[1..]))
}
