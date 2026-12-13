import { memo } from 'react';
import type { ParsedSmartTable } from './smartTable';

export const ClipboardTablePreview = memo(function ClipboardTablePreview({
  table,
}: {
  table: ParsedSmartTable;
}) {
  const headerRow = table.hasHeader ? table.rows[0] : null;
  const bodyRows = table.hasHeader ? table.rows.slice(1) : table.rows;

  const renderCell = (cell: string) => (
    cell.length > 0
      ? <span className="clipboard-table-cell-text">{cell}</span>
      : <span className="clipboard-table-cell-empty" aria-hidden="true">—</span>
  );

  return <div className="clipboard-table-preview" data-format={table.format} data-tauri-drag-region="false">
    <div className="clipboard-table-wrap">
      <table className="clipboard-table">
        {headerRow && <thead>
          <tr>
            {headerRow.map((cell, cIdx) => <th key={`h:${cIdx}`} scope="col">{renderCell(cell)}</th>)}
          </tr>
        </thead>}
        <tbody>
          {bodyRows.map((row, rIdx) => <tr key={`r:${rIdx}`}>
            {row.map((cell, cIdx) => <td key={`b:${rIdx}:${cIdx}`}>{renderCell(cell)}</td>)}
          </tr>)}
        </tbody>
      </table>
    </div>
  </div>;
});
