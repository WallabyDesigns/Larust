use super::{internal, Connection};
use larust_core::AppError;
use rusqlite::{
    params_from_iter,
    types::{Value, ValueRef},
};
use sqlx::any::{AnyRow, AnyTypeInfoKind};
use sqlx_core::any::{AnyColumn, AnyTypeInfo, AnyValue, AnyValueKind};
use std::{mem::size_of, ops::Range, sync::Arc};

const MAX_BUFFER_BYTES: usize = 1024 * 1024;

pub(crate) struct QueryRows {
    row: AnyRow,
    values: Vec<BufferedValue>,
    text: String,
}

enum BufferedValue {
    Value(AnyValueKind),
    Text(Range<usize>),
}

impl BufferedValue {
    fn decode_into(self, target: &mut AnyValue, text: &str) {
        target.kind = match self {
            Self::Value(kind) => kind,
            Self::Text(range) => {
                let value = &text[range];
                if let AnyValueKind::Text(owned) = &mut target.kind {
                    if let Some(string) = Arc::get_mut(owned) {
                        string.clear();
                        string.push_str(value);
                        return;
                    }
                }
                AnyValueKind::Text(Arc::new(value.to_owned()))
            }
        };
    }
}

impl QueryRows {
    /// Decode the result of a query with LIMIT 1.
    pub(crate) fn decode_first<T: for<'row> sqlx::FromRow<'row, AnyRow>>(
        mut self,
    ) -> Result<Option<T>, AppError> {
        if self.row.columns.is_empty() {
            return Ok(None);
        }
        self.row.values.extend(self.values.into_iter().map(|value| {
            let mut target = AnyValue {
                kind: AnyValueKind::Null(AnyTypeInfoKind::Null),
            };
            value.decode_into(&mut target, &self.text);
            target
        }));
        T::from_row(&self.row).map(Some).map_err(internal)
    }

    pub(crate) fn decode<T: for<'row> sqlx::FromRow<'row, AnyRow>>(
        mut self,
    ) -> Result<Vec<T>, AppError> {
        if self.row.columns.is_empty() {
            return Ok(Vec::new());
        }
        let width = self.row.columns.len();
        self.row.values.resize_with(width, || AnyValue {
            kind: AnyValueKind::Null(AnyTypeInfoKind::Null),
        });
        let mut models = Vec::with_capacity(self.values.len() / width);
        let mut values = self.values.into_iter();
        while values.len() != 0 {
            for (target, value) in self.row.values.iter_mut().zip(values.by_ref()) {
                value.decode_into(target, &self.text);
            }
            models.push(T::from_row(&self.row).map_err(internal)?);
        }
        Ok(models)
    }
}

/// Preserve SQLx's AnyRow for app-defined FromRow implementations. If a
/// schema's column metadata needs SQLx-specific interpretation, use SQLx.
/// The owned buffer caps its estimated size so the fallback can decode one
/// batch at a time for larger lists.
pub(crate) fn fetch(
    conn: &Connection,
    sql: &str,
    bindings: &[Value],
) -> Result<Option<QueryRows>, AppError> {
    let mut statement = conn.prepare_cached(sql).map_err(internal)?;
    let mut rows = statement
        .query(params_from_iter(bindings))
        .map_err(internal)?;
    let Some(first) = rows.next().map_err(internal)? else {
        return Ok(Some(QueryRows {
            row: AnyRow {
                column_names: Arc::default(),
                columns: Vec::new(),
                values: Vec::new(),
            },
            values: Vec::new(),
            text: String::new(),
        }));
    };

    let statement = first.as_ref();
    let mut column_names = sqlx_core::HashMap::with_capacity(statement.column_count());
    let mut columns = Vec::with_capacity(statement.column_count());
    for (ordinal, column) in statement.columns().enumerate() {
        let Some(kind) = column.decl_type().and_then(column_kind) else {
            return Ok(None);
        };
        let name = column.name().to_owned().into();
        columns.push(AnyColumn {
            ordinal,
            name,
            type_info: AnyTypeInfo { kind },
        });
        column_names.insert(columns[ordinal].name.clone(), ordinal);
    }
    let mut values = Vec::new();
    let mut text = String::new();
    let mut bytes = 0;
    // Use the first row's strings directly. Point reads and one-row
    // lists avoid allocating a separate text buffer.
    if !append_values(first, &columns, &mut values, None, &mut bytes)? {
        return Ok(None);
    }
    while let Some(next) = rows.next().map_err(internal)? {
        if !append_values(next, &columns, &mut values, Some(&mut text), &mut bytes)? {
            return Ok(None);
        }
    }
    Ok(Some(QueryRows {
        row: AnyRow {
            column_names: Arc::new(column_names),
            values: Vec::new(),
            columns,
        },
        values,
        text,
    }))
}

fn column_kind(declared_type: &str) -> Option<AnyTypeInfoKind> {
    use AnyTypeInfoKind::*;
    let kind = declared_type.to_ascii_lowercase();
    match kind.as_str() {
        "int4" => Some(Integer),
        _ if kind.contains("int") => Some(BigInt),
        _ if ["char", "clob", "text"].iter().any(|s| kind.contains(s)) => Some(Text),
        _ if kind.contains("blob") => Some(Blob),
        _ if ["real", "floa", "doub"].iter().any(|s| kind.contains(s)) => Some(Double),
        _ => None,
    }
}

fn append_values(
    row: &rusqlite::Row<'_>,
    columns: &[AnyColumn],
    values: &mut Vec<BufferedValue>,
    mut text: Option<&mut String>,
    bytes: &mut usize,
) -> Result<bool, AppError> {
    for col in columns {
        let value = row.get_ref(col.ordinal).map_err(internal)?;
        let payload = match value {
            ValueRef::Text(bytes) | ValueRef::Blob(bytes) => bytes.len(),
            _ => 0,
        };
        *bytes = bytes
            .saturating_add(payload)
            .saturating_add(size_of::<BufferedValue>());
        if *bytes > MAX_BUFFER_BYTES {
            return Ok(false);
        }
        let kind = match value {
            ValueRef::Null => AnyValueKind::Null(col.type_info.kind),
            ValueRef::Integer(value) => AnyValueKind::BigInt(value),
            ValueRef::Real(value) => AnyValueKind::Double(value),
            ValueRef::Text(value) => {
                let value = std::str::from_utf8(value).map_err(internal)?;
                if let Some(text) = text.as_deref_mut() {
                    let start = text.len();
                    text.push_str(value);
                    values.push(BufferedValue::Text(start..text.len()));
                    continue;
                }
                AnyValueKind::Text(Arc::new(value.to_owned()))
            }
            ValueRef::Blob(value) => AnyValueKind::Blob(Arc::new(value.to_vec())),
        };
        values.push(BufferedValue::Value(kind));
    }
    Ok(true)
}
