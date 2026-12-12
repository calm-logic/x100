const SAMPLE: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub head: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

pub fn parse(data: &[u8], tab: bool, with_head: bool) -> Result<Table, String> {
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(if tab { b'\t' } else { b',' })
        .has_headers(false)
        .flexible(true)
        .from_reader(data);
    let mut records = reader.records();
    let first = if with_head { records.next() } else { None };
    let head = match first {
        Some(r) => r
            .map_err(|e| e.to_string())?
            .iter()
            .map(str::to_owned)
            .collect(),
        None => Vec::new(),
    };
    let rows = records
        .map(|r| {
            r.map(|r| r.iter().map(str::to_owned).collect())
                .map_err(|e| e.to_string())
        })
        .collect::<Result<_, _>>()?;
    Ok(Table { head, rows })
}

pub fn first_line(cell: &str) -> &str {
    cell.lines().next().unwrap_or("")
}

impl Table {
    pub fn columns(&self) -> usize {
        self.rows
            .iter()
            .map(Vec::len)
            .chain([self.head.len()])
            .max()
            .unwrap_or(0)
    }

    pub fn longest(&self) -> Vec<usize> {
        (0..self.columns())
            .map(|c| {
                std::iter::once(&self.head)
                    .chain(self.rows.iter().take(SAMPLE))
                    .filter_map(|r| r.get(c))
                    .map(|cell| first_line(cell).chars().count())
                    .max()
                    .unwrap_or(0)
            })
            .collect()
    }

    pub fn extend(&mut self, more: Table) {
        self.rows.extend(more.rows);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_fields_with_commas_and_newlines_are_one_cell_each() {
        let data = b"name,note,count\n\"Ada, Countess\",\"first line\nsecond line\",3\nBob,\"said \"\"hi\"\"\",4\nshort\n";
        let t = parse(data, false, true).unwrap();
        assert_eq!(t.head, ["name", "note", "count"]);
        assert_eq!(t.rows.len(), 3);
        assert_eq!(t.rows[0], ["Ada, Countess", "first line\nsecond line", "3"]);
        assert_eq!(t.rows[1][1], "said \"hi\"");
        assert_eq!(t.rows[2], ["short"]);
        assert_eq!(t.columns(), 3);
        assert_eq!(t.longest(), [13, 10, 5]);
        let tsv = parse(b"a\tb\n1\t2\n", true, true).unwrap();
        assert_eq!(tsv.rows, [["1", "2"]]);
        let page = parse(b"5,6\n7,8\n", false, false).unwrap();
        assert_eq!(page.rows.len(), 2, "a later page has no header row");
    }
}
