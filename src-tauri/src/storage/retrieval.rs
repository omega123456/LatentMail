use rusqlite::{params, Connection, Result};

use crate::storage::EmbeddingRepository;

pub const CANDIDATE_BUDGET: i64 = 1360;
pub const SIMILARITY_FLOOR: f64 = 0.5;

pub fn similarity_from_distance(distance: f64) -> f64 {
    1.0 - distance
}

pub fn passage_body(chunk_index: usize, raw: &str) -> &str {
    if chunk_index == 0 {
        return raw.split_once("\n\n").map_or(raw, |(_, rest)| rest);
    }
    raw
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RetrievalFilters {
    pub date_from: Option<i64>,
    pub date_to: Option<i64>,
    pub sender: Option<String>,
    pub recipient: Option<String>,
    pub folder: Option<String>,
    pub has_attachment: Option<bool>,
    pub is_read: Option<bool>,
    pub is_starred: Option<bool>,
}

impl RetrievalFilters {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CandidatePassage {
    pub message_seq: i64,
    pub chunk_index: i64,
    pub distance: f64,
    pub sent_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PassageSource {
    pub message_seq: i64,
    pub message_id: String,
    pub thread_id: String,
    pub sender: String,
    pub recipients: String,
    pub subject: String,
    pub sent_at: i64,
    pub plain_body: Option<String>,
    pub html_body: Option<String>,
    pub truncated_body: Option<String>,
    pub has_attachments: bool,
    pub attachment_count: i64,
    pub is_starred: bool,
    pub is_unread: bool,
}

pub struct CandidateQuery<'a> {
    pub account_id: &'a str,
    pub vector: &'a [f32],
    pub limit: i64,
    pub filters: &'a RetrievalFilters,
}

pub struct RetrievalRepository;

const CANDIDATE_SQL: &str = "SELECT e.message_seq,e.chunk_index,v.distance,m.sent_at FROM {table} v CROSS JOIN message_embeddings e ON e.seq=v.rowid CROSS JOIN messages m ON m.seq=e.message_seq WHERE v.embedding MATCH ?1 AND k=?2 AND e.account_id=?3";

const FILTERED_CANDIDATE_SQL: &str = "{candidates} AND v.rowid IN (SELECT c.seq FROM message_embeddings c CROSS JOIN messages f ON f.seq=c.message_seq WHERE c.account_id=?3 AND (?4 IS NULL OR f.sent_at>=?4) AND (?5 IS NULL OR f.sent_at<=?5) AND (?6 IS NULL OR f.sender LIKE '%'||?6||'%') AND (?7 IS NULL OR f.recipients LIKE '%'||?7||'%') AND (?8 IS NULL OR EXISTS (SELECT 1 FROM message_labels ml JOIN labels l ON l.account_id=ml.account_id AND l.id=ml.label_id WHERE ml.account_id=f.account_id AND ml.message_id=f.id AND l.name=?8)) AND (?9 IS NULL OR f.has_attachments=?9) AND (?10 IS NULL OR f.is_unread=?10) AND (?11 IS NULL OR f.is_starred=?11))";

const SOURCES_SQL: &str = "SELECT m.seq,m.id,m.thread_id,m.sender,m.recipients,m.subject,m.sent_at,m.plain_body,m.html_body,m.truncated_body,m.has_attachments,(SELECT COUNT(*) FROM message_attachments a WHERE a.account_id=m.account_id AND a.message_id=m.id),m.is_starred,m.is_unread FROM json_each(?2) r CROSS JOIN messages m ON m.seq=r.value WHERE m.account_id=?1";

impl RetrievalRepository {
    pub fn candidate_sql(table: &str, filtered: bool) -> String {
        let candidates = CANDIDATE_SQL.replace("{table}", table);
        if filtered {
            return FILTERED_CANDIDATE_SQL.replace("{candidates}", &candidates);
        }
        candidates
    }

    pub fn candidates(
        connection: &Connection,
        query: &CandidateQuery<'_>,
    ) -> Result<Vec<CandidatePassage>> {
        let table = EmbeddingRepository::table_name(EmbeddingRepository::account_seq(
            connection,
            query.account_id,
        )?);
        let bytes: Vec<u8> = query
            .vector
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let filtered = !query.filters.is_empty();
        let mut statement = connection.prepare_cached(&Self::candidate_sql(&table, filtered))?;
        let read = |row: &rusqlite::Row<'_>| {
            Ok(CandidatePassage {
                message_seq: row.get(0)?,
                chunk_index: row.get(1)?,
                distance: row.get(2)?,
                sent_at: row.get(3)?,
            })
        };
        if filtered {
            return statement
                .query_map(
                    params![
                        bytes,
                        query.limit,
                        query.account_id,
                        query.filters.date_from,
                        query.filters.date_to,
                        query.filters.sender,
                        query.filters.recipient,
                        query.filters.folder,
                        query.filters.has_attachment,
                        query.filters.is_read.map(|read| !read),
                        query.filters.is_starred,
                    ],
                    read,
                )?
                .collect();
        }
        statement
            .query_map(params![bytes, query.limit, query.account_id], read)?
            .collect()
    }

    pub fn sources(
        connection: &Connection,
        account_id: &str,
        message_seqs: &[i64],
    ) -> Result<Vec<PassageSource>> {
        let requested = serde_json::Value::from(message_seqs).to_string();
        connection
            .prepare_cached(SOURCES_SQL)?
            .query_map(params![account_id, requested], |row| {
                Ok(PassageSource {
                    message_seq: row.get(0)?,
                    message_id: row.get(1)?,
                    thread_id: row.get(2)?,
                    sender: row.get(3)?,
                    recipients: row.get(4)?,
                    subject: row.get(5)?,
                    sent_at: row.get(6)?,
                    plain_body: row.get(7)?,
                    html_body: row.get(8)?,
                    truncated_body: row.get(9)?,
                    has_attachments: row.get(10)?,
                    attachment_count: row.get(11)?,
                    is_starred: row.get(12)?,
                    is_unread: row.get(13)?,
                })
            })?
            .collect()
    }
}
