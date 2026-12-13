//! Workers held after failed turns of their provider (FEAT-004 design, "Failed turns reported
//! upward"; CHG-001, decisions 4 and 5).
//!
//! A turn the provider failed is stored with its reason (`reported:failed:provider`, or
//! `abandoned:start_failed:provider` for a start it refused), so the failures in a row are read
//! from the worker's turns since its last completed one; `participant.retries` counts the
//! retries since then. A hold, the turn's end that makes it, and the alerts to the workers'
//! starters are written in one transaction, all or nothing.

use descant_domain::batch::Batch;
use descant_domain::ids::{ParticipantId, TeamId, TurnId};
use rusqlite::{Connection, TransactionBehavior};

use crate::codec::sql;
use crate::{RecordKind, Store, StoreError, codec, write};

/// One alert: mail of kind `alert`, written by Descant alone, sent in the held or waiting
/// worker's name, whatever the score's routes say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    /// The team.
    pub team: TeamId,
    /// The worker it is about, which sends it.
    pub worker: ParticipantId,
    /// Who it is for.
    pub recipient: ParticipantId,
    /// Its client id, one per worker, turn and recipient: a repeat writes nothing.
    pub client_id: String,
    /// Its text.
    pub body: String,
}

/// A hold to write: the worker, the turn whose failure holds it, and the words for the team's
/// record, which name no text of the agent's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hold {
    /// The team.
    pub team: TeamId,
    /// The worker held.
    pub worker: ParticipantId,
    /// The turn whose failure holds it.
    pub turn: TurnId,
    /// The words for the team's record.
    pub detail: String,
}

/// A worker's hold and retries, as the store holds them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HoldState {
    /// The turn whose failure held it, when it is held.
    pub held: Option<TurnId>,
    /// Its retries since its last completed turn.
    pub retries: u32,
}

impl Store {
    /// The turns of `worker` its provider failed since its last completed turn.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn provider_failures(&self, worker: ParticipantId) -> Result<u32, StoreError> {
        let count: i64 = self
            .conn
            .prepare_cached(
                "SELECT count(*) FROM turn
                 WHERE participant = ?1
                   AND reason IN ('reported:failed:provider', 'abandoned:start_failed:provider')
                   AND id > coalesce((SELECT max(id) FROM turn
                                      WHERE participant = ?1 AND state = 'completed'), 0)",
            )?
            .query_row([sql(worker.get())?], |row| row.get(0))?;
        u32::try_from(count).map_err(|_| StoreError::Corrupt("a count of failed turns".into()))
    }

    /// Whether `worker` is held, and its retries since its last completed turn.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] or [`StoreError::Corrupt`].
    pub fn hold_of(&self, worker: ParticipantId) -> Result<HoldState, StoreError> {
        let (held, retries): (Option<i64>, i64) = self
            .conn
            .prepare_cached("SELECT held, retries FROM participant WHERE id = ?1")?
            .query_row([sql(worker.get())?], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(HoldState {
            held: held.map(codec::id).transpose()?.map(TurnId::new),
            retries: u32::try_from(retries)
                .map_err(|_| StoreError::Corrupt("a participant's retries".into()))?,
        })
    }

    /// Applies `batch`, which ends the held worker's turn, holds the worker, records the hold
    /// in the team's record and writes `alerts`, in one transaction.
    ///
    /// # Errors
    ///
    /// [`StoreError::Refused`] when the batch breaks the write rule; [`StoreError::Database`].
    pub fn apply_holding(
        &mut self,
        batch: &Batch,
        hold: &Hold,
        alerts: &[Alert],
    ) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        write::apply(&tx, batch)?;
        tx.prepare_cached("UPDATE participant SET held = ?2 WHERE id = ?1")?
            .execute((sql(hold.worker.get())?, sql(hold.turn.get())?))?;
        insert_record(&tx, hold.team, hold.worker, RecordKind::Held, &hold.detail)?;
        crate::crash_point("hold");
        insert_alerts(&tx, alerts)?;
        tx.commit()?;
        Ok(())
    }

    /// Writes `alerts`; one whose client id was used before writes nothing.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn send_alerts(&mut self, alerts: &[Alert]) -> Result<(), StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_alerts(&tx, alerts)?;
        tx.commit()?;
        Ok(())
    }

    /// Ends `worker`'s hold, counts the retry, and writes `detail` to `team`'s record, in one
    /// transaction; `false`, changing nothing, when it is not held. Its pending mail, marked
    /// redelivered when its turn ended, is offered at its next offer.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`].
    pub fn retry(
        &mut self,
        team: TeamId,
        worker: ParticipantId,
        by: ParticipantId,
        detail: &str,
    ) -> Result<bool, StoreError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx
            .prepare_cached(
                "UPDATE participant SET held = NULL, retries = retries + 1
                 WHERE id = ?1 AND held IS NOT NULL",
            )?
            .execute([sql(worker.get())?])?;
        if changed == 0 {
            return Ok(false);
        }
        crate::crash_point("retry");
        insert_record(&tx, team, by, RecordKind::Retry, detail)?;
        tx.commit()?;
        Ok(true)
    }
}

/// Writes each alert once: an alert already written under its client id writes nothing. A
/// participant chooses its own client ids, so the worker an alert is about may have used that
/// id for a mail of its own, to keep the alert from being written; the alert then takes the id
/// with a suffix it cannot guess.
fn insert_alerts(conn: &Connection, alerts: &[Alert]) -> Result<(), StoreError> {
    for alert in alerts {
        let sender = sql(alert.worker.get())?;
        let written: bool = conn
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM mail
                 WHERE sender = ?1 AND kind = 'alert'
                   AND (client_id = ?2 OR substr(client_id, 1, length(?2) + 1) = ?2 || '~'))",
            )?
            .query_row((sender, alert.client_id.as_str()), |row| row.get(0))?;
        if written {
            continue;
        }
        conn.prepare_cached(
            "INSERT INTO mail (team, sender, recipient, client_id, body, state, turn,
                               redelivered, event, kind, reply_to)
             VALUES (?1, ?2, ?3,
                     CASE WHEN EXISTS (SELECT 1 FROM mail WHERE sender = ?2 AND client_id = ?4)
                          THEN ?4 || '~' || lower(hex(randomblob(8))) ELSE ?4 END,
                     ?5, 'recorded', NULL, 0, NULL, 'alert', NULL)",
        )?
        .execute((
            sql(alert.team.get())?,
            sender,
            sql(alert.recipient.get())?,
            alert.client_id.as_str(),
            alert.body.as_str(),
        ))?;
        crate::crash_point("alert");
    }
    Ok(())
}

fn insert_record(
    conn: &Connection,
    team: TeamId,
    participant: ParticipantId,
    kind: RecordKind,
    detail: &str,
) -> Result<(), StoreError> {
    conn.prepare_cached(
        "INSERT INTO record (team, participant, kind, detail) VALUES (?1, ?2, ?3, ?4)",
    )?
    .execute((
        sql(team.get())?,
        sql(participant.get())?,
        codec::record_kind_to_sql(kind),
        detail,
    ))?;
    Ok(())
}
