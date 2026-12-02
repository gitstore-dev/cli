//! Seed-owned repositories reuse the sync transport, credentials and ref lease.
use super::*;

pub fn fetch(
    repo: &Repository,
    effective: &Effective,
    url: &str,
    branch: &str,
    timeout: Duration,
) -> Result<Option<Oid>> {
    let _safe = isolate(repo)?;
    let transport = Transport::new(effective, timeout, vec![url.into()])?;
    let mut remote = lib(repo.remote_anonymous(url))?;
    let (found, any) = {
        let connection = transport.result(
            remote.connect_auth(
                git2::Direction::Fetch,
                Some(transport.callbacks(None)),
                None,
            ),
            false,
        )?;
        let heads = transport.result(connection.list(), false)?;
        (
            heads.iter().find(|h| h.name() == branch).map(|h| h.oid()),
            heads.iter().any(|h| h.name().starts_with("refs/heads/")),
        )
    };
    if found.is_none() && any {
        return Err(Error::new(
            5,
            "CONFLICT",
            "Seed branch is absent in a nonempty repository",
        ));
    }
    if let Some(expected) = found {
        let mut options = transport.fetch(url);
        transport.result(
            remote.fetch(
                &[&format!("+{branch}:refs/seed/fetched")],
                Some(&mut options),
                None,
            ),
            false,
        )?;
        let fetched = lib(repo.refname_to_id("refs/seed/fetched"))?;
        if fetched != expected {
            return Err(Error::new(
                5,
                "CONFLICT",
                "Seed target advanced during fetch",
            ));
        }
    }
    transport.timeout()?;
    Ok(found)
}
pub fn push(
    repo: &Repository,
    effective: &Effective,
    url: &str,
    branch: &str,
    old: Option<Oid>,
    next: Oid,
    timeout: Duration,
) -> Result<()> {
    let _safe = isolate(repo)?;
    let transport = Transport::new(effective, timeout, vec![url.into()])?;
    let mut remote = lib(repo.remote_anonymous(url))?;
    let mut options = PushOptions::new();
    options
        .remote_callbacks(transport.callbacks(Some(old.unwrap_or(Oid::ZERO_SHA1))))
        .follow_redirects(RemoteRedirect::None);
    let result = remote.push(&[&format!("{next}:{branch}")], Some(&mut options));
    drop(options);
    transport.result(result, true).map_err(|mut error| {
        error.revision = Some(next.to_string());
        error
    })
}
