use crate::certificate::{Certificate, DateTime};
use crate::roots::{Root, roots};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    NoCertificate,
    OtherHost,
    OutOfDate,
    NotAllowed,
    UnknownRoot,
    NoProof,
}

impl Problem {
    pub fn text(self) -> &'static str {
        match self {
            Self::NoCertificate => "the server sent no certificate that can be read",
            Self::OtherHost => "the certificate is for another host",
            Self::OutOfDate => "a certificate is out of date",
            Self::NotAllowed => "a certificate is used for something that it does not allow",
            Self::UnknownRoot => "no known authority signed the certificate",
            Self::NoProof => "the server did not prove that the certificate is its own",
        }
    }
}

fn is_in_date(certificate: &Certificate, now: Option<&DateTime>) -> bool {
    now.is_none_or(|now| certificate.has_started(now) && !certificate.has_ended(now))
}

fn root_of<'a>(certificate: &Certificate, list: &'a [u8]) -> Option<Root<'a>> {
    roots(list).find(|root| root.subject == certificate.issuer && certificate.verify(&root.key).is_ok())
}

fn may_sign(authority: &Certificate, authorities_below: usize) -> bool {
    let limits = &authority.limits;
    limits.is_authority
        && limits.may_sign_certificates
        && limits.most_authorities_below.is_none_or(|most| authorities_below <= most)
}

/// Servers send the rest of the chain in any order, and more than is needed.
pub(crate) fn check<'a>(
    chain: &[Certificate],
    host: &[u8],
    now: Option<&DateTime>,
    list: &'a [u8],
) -> Result<Root<'a>, Problem> {
    let mut current = chain.first().ok_or(Problem::NoCertificate)?;
    if !current.is_for_host(host) {
        return Err(Problem::OtherHost);
    }
    if !current.limits.may_sign_handshakes {
        return Err(Problem::NotAllowed);
    }
    for authorities_below in 0..chain.len() {
        if !is_in_date(current, now) {
            return Err(Problem::OutOfDate);
        }
        if !current.limits.is_for_servers || !current.limits.are_all_known {
            return Err(Problem::NotAllowed);
        }
        if let Some(root) = root_of(current, list) {
            return Ok(root);
        }
        let signed_it = |other: &&Certificate| {
            !core::ptr::eq(*other, current) && other.subject == current.issuer && current.verify(&other.key).is_ok()
        };
        let next = chain[1..].iter().find(signed_it).ok_or(Problem::UnknownRoot)?;
        if !may_sign(next, authorities_below) {
            return Err(Problem::NotAllowed);
        }
        current = next;
    }
    Err(Problem::UnknownRoot)
}
