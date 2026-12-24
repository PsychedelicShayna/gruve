//! A network of its own for a program, with one door in it.
//!
//! A new network is empty. The program, between its start and its first instruction, opens the door
//! there itself: a socket that listens. It hands that socket to us, and we answer it from outside.
//! A socket stays in the network in which it was made, whoever holds it.

use std::io::{self, IoSlice, IoSliceMut};
use std::mem::MaybeUninit;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::Command;

use rustix::fs::{Mode, OFlags, open};
use rustix::io::write;
use rustix::ioctl::{Setter, ioctl};
use rustix::net::{
    AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags, SocketFlags, SocketType, bind, listen, recvmsg, sendmsg,
    socket_with,
};
use rustix::process::{getgid, getuid};
use rustix::thread::{UnshareFlags, unshare_unsafe};
use tokio::io::Interest;
use tokio::net::TcpListener;

/// The new network is empty, so any port is free.
pub const DOOR: SocketAddr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 3128));

const WAITING: i32 = 128;

/// Where the listening socket arrives.
pub struct Handover(tokio::net::UnixStream);

/// The kernel's `struct ifreq`, as far as it is about flags.
#[repr(C)]
struct InterfaceFlags {
    name: [u8; 16],
    flags: i16,
    rest: [u8; 22],
}

const SET_INTERFACE_FLAGS: rustix::ioctl::Opcode = 0x8914;
const IS_UP: i16 = 1;

/// Runs between fork and exec, where nothing may be allocated.
fn open_door(user: &[u8], group: &[u8], ours: BorrowedFd) -> io::Result<()> {
    let tell = |path: &str, words: &[u8]| -> io::Result<()> {
        let file = open(path, OFlags::WRONLY, Mode::empty())?;
        write(&file, words)?;
        Ok(())
    };
    // SAFETY: This process has one thread and shares no memory, because it was just forked.
    unsafe { unshare_unsafe(UnshareFlags::NEWUSER | UnshareFlags::NEWNET) }?;
    // The person stays who they are, and gets no rights that they did not have.
    tell("/proc/self/setgroups", b"deny")?;
    tell("/proc/self/uid_map", user)?;
    tell("/proc/self/gid_map", group)?;

    // The program itself does not get it, only we do.
    let (inet, stream) = (AddressFamily::INET, SocketType::STREAM);
    let door = socket_with(inet, stream, SocketFlags::CLOEXEC, None)?;
    let mut name = [0; 16];
    name[..2].copy_from_slice(b"lo");
    let up = InterfaceFlags {
        name,
        flags: IS_UP,
        rest: [0; 22],
    };
    // SAFETY: This request reads a `struct ifreq` and nothing else.
    unsafe { ioctl(&door, Setter::<SET_INTERFACE_FLAGS, _>::new(up)) }?;
    bind(&door, &DOOR)?;
    listen(&door, WAITING)?;

    let doors = [door.as_fd()];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut message = SendAncillaryBuffer::new(&mut space);
    message.push(SendAncillaryMessage::ScmRights(&doors));
    sendmsg(
        ours,
        &[IoSlice::new(b"!")],
        &mut message,
        SendFlags::empty(),
    )?;
    Ok(())
}

pub fn put_apart(command: &mut Command) -> io::Result<Handover> {
    let (ours, theirs) = UnixStream::pair()?;
    ours.set_nonblocking(true)?;
    let user = format!("{0} {0} 1", getuid().as_raw()).into_bytes();
    let group = format!("{0} {0} 1", getgid().as_raw()).into_bytes();
    let theirs = OwnedFd::from(theirs);
    // SAFETY: It only makes system calls, with memory that is there already.
    unsafe { command.pre_exec(move || open_door(&user, &group, theirs.as_fd())) };
    Ok(Handover(tokio::net::UnixStream::from_std(ours)?))
}

impl Handover {
    pub async fn receive(self) -> io::Result<TcpListener> {
        let receive = || -> io::Result<OwnedFd> {
            let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
            let mut message = RecvAncillaryBuffer::new(&mut space);
            let mut byte = [0];
            let flags = RecvFlags::CMSG_CLOEXEC;
            recvmsg(
                &self.0,
                &mut [IoSliceMut::new(&mut byte)],
                &mut message,
                flags,
            )?;
            let mut doors = message.drain().filter_map(|it| match it {
                RecvAncillaryMessage::ScmRights(mut doors) => doors.next(),
                _ => None,
            });
            doors.next().ok_or(io::ErrorKind::UnexpectedEof.into())
        };
        let door = self.0.async_io(Interest::READABLE, receive).await?;
        let door = std::net::TcpListener::from(door);
        door.set_nonblocking(true)?;
        TcpListener::from_std(door)
    }
}
