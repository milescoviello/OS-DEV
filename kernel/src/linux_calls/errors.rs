use crate::files;
use crate::user::NotMapped;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Errno(pub u16);

macro_rules! errors {
    ($($name:ident $number:literal)*) => { $(pub const $name: Errno = Errno($number);)* };
}

errors! {
    EPERM 1 ENOENT 2 ESRCH 3 EINTR 4 EIO 5 ENXIO 6 E2BIG 7 ENOEXEC 8 EBADF 9 ECHILD 10 EAGAIN 11 ENOMEM 12 EACCES 13 EFAULT 14 EBUSY 16 EEXIST 17
    EXDEV 18
    ENODEV 19 ENOTDIR 20 EISDIR 21 EINVAL 22 ENFILE 23 EMFILE 24 ENOTTY 25 ETXTBSY 26 EFBIG 27 ENOSPC 28 ESPIPE 29 EROFS 30 ENOTBLK 15 EPIPE 32 ERANGE 34 EDEADLK 35 ENAMETOOLONG 36 ENOLCK 37
    ENOMSG 42 EIDRM 43 ENODATA 61 ETIME 62 EPROTO 71 ENOSYS 38 EBADFD 77 ENOTEMPTY 39 ELOOP 40 ENOTSOCK 88 EDESTADDRREQ 89 EMSGSIZE 90 EPROTOTYPE 91 EOVERFLOW 75 EPROTONOSUPPORT 93 ESOCKTNOSUPPORT 94 EOPNOTSUPP 95 EAFNOSUPPORT 97 EADDRINUSE 98
    EADDRNOTAVAIL 99
    ENETUNREACH 101 ECONNRESET 104 ENOBUFS 105 ENOTCONN 107 ETIMEDOUT 110 ECONNREFUSED 111
    START_AGAIN 512
}

impl From<NotMapped> for Errno {
    fn from(_: NotMapped) -> Self {
        EFAULT
    }
}

impl From<files::Error> for Errno {
    fn from(error: files::Error) -> Self {
        match error {
            files::Error::Failed => ENOENT,
            files::Error::Full => ENOSPC,
            files::Error::Exists => EEXIST,
            files::Error::Unsupported => EPERM,
            files::Error::IsDirectory => EISDIR,
            files::Error::NotDirectory => ENOTDIR,
            files::Error::NotEmpty => ENOTEMPTY,
            files::Error::IntoItself => EINVAL,
            files::Error::TooManyLinks | files::Error::LeadsAway => ELOOP,
        }
    }
}

impl Errno {
    pub fn from_linux(result: i32) -> Result<i32, Self> {
        if result < 0 { Err(Self(result.unsigned_abs() as u16)) } else { Ok(result) }
    }

    pub fn word(self) -> u64 {
        (-i64::from(self.0)).cast_unsigned()
    }
}
