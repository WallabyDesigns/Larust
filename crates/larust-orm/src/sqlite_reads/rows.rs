use super::{internal, Connection};
use larust_core::AppError;
use rusqlite::{
    params_from_iter,
    types::{Value, ValueRef},
};
use sqlx::any::{AnyRow, AnyTypeInfoKind};
use sqlx_core::any::{AnyColumn, AnyTypeInfo, AnyValue, AnyValueKind};
use std::{mem::size_of, sync::Arc};

const MAX_BUFFER_BYTES: usize = 1024 * 1024;

pub(crate) struct QueryRows {
    row: AnyRow,
    values: Vec<AnyValue>,
}

impl QueryRows {
    /// Decode the result of a query with LIMIT 1.
    pub(crate) fn decode_first<T: for<'row> sqlx::FromRow<'row, AnyRow>>(
        mut self,
    ) -> Result<Option<T>, AppError> {
        if self.row.columns.is_empty() {
            return Ok(None);
        }
        self.row.values = self.values;
        T::from_row(&self.row).map(Some).map_err(internal)
    }

    pub(crate) fn decode<T: for<'row> sqlx::FromRow<'row, AnyRow>>(
        mut self,
    ) -> Result<Vec<T>, AppError> {
        if self.row.columns.is_empty() {
            return Ok(Vec::new());
        }
        let width = self.row.columns.len();
        self.row.values.reserve_exact(width);
        let mut models = Vec::with_capacity(self.values.len() / width);
        let mut values = self.values.into_iter();
        while values.len() != 0 {
            self.row.values.extend(values.by_ref().take(width));
            models.push(T::from_row(&self.row).map_err(internal)?);
            self.row.values.clear();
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
    let mut bytes = 0;
    if !append_values(first, &columns, &mut values, &mut bytes)? {
        return Ok(None);
    }
    while let Some(next) = rows.next().map_err(internal)? {
        if !append_values(next, &columns, &mut values, &mut bytes)? {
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
    values: &mut Vec<AnyValue>,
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
            .saturating_add(size_of::<AnyValue>());
        if *bytes > MAX_BUFFER_BYTES {
            return Ok(false);
        }
        let kind = match value {
            ValueRef::Null => AnyValueKind::Null(col.type_info.kind),
            ValueRef::Integer(value) => AnyValueKind::BigInt(value),
            ValueRef::Real(value) => AnyValueKind::Double(value),
            ValueRef::Text(value) => AnyValueKind::Text(Arc::new(
                std::str::from_utf8(value).map_err(internal)?.to_owned(),
            )),
            ValueRef::Blob(value) => AnyValueKind::Blob(Arc::new(value.to_vec())),
        };
        values.push(AnyValue { kind });
    }
    Ok(true)
}
