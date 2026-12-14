import { Fragment, type ReactNode } from 'react';
import type { Translate } from '../shared/i18n';
import type { MarkdownBlock, MarkdownInline } from './smartMarkdown';

function renderInlines(
  inlines: MarkdownInline[],
  keyPrefix: string,
  t: Translate,
  onOpenLink?: (href: string) => void,
): ReactNode {
  return inlines.map((node, index) => {
    const key = `${keyPrefix}-${index}`;
    if (node.type === 'text') return <Fragment key={key}>{node.text}</Fragment>;
    if (node.type === 'break') return <br key={key} />;
    if (node.type === 'code') return <code key={key} className="clipboard-md-code-inline">{node.text}</code>;
    if (node.type === 'strong') return <strong key={key}>{renderInlines(node.children, key, t, onOpenLink)}</strong>;
    if (node.type === 'em') return <em key={key}>{renderInlines(node.children, key, t, onOpenLink)}</em>;
    if (node.type === 'del') return <del key={key}>{renderInlines(node.children, key, t, onOpenLink)}</del>;
    if (node.type === 'image') {
      const label = node.alt || t('clipboardMarkdownImagePlaceholder');
      return <span key={key} className="clipboard-md-image-placeholder">[{label}]</span>;
    }
    const content = renderInlines(node.children, key, t, onOpenLink);
    if (onOpenLink) {
      return <a
        key={key}
        href={node.href}
        className="clipboard-md-link"
        rel="noreferrer noopener"
        draggable={false}
        onAuxClick={(event) => event.preventDefault()}
        onDragStart={(event) => event.preventDefault()}
        onClick={(event) => {
          event.preventDefault();
          onOpenLink(node.href);
        }}
      >
        {content}
      </a>;
    }
    return <span key={key} className="clipboard-md-link clipboard-md-link-static">{content}</span>;
  });
}

function renderBlocks(
  blocks: MarkdownBlock[],
  keyPrefix: string,
  t: Translate,
  onOpenLink?: (href: string) => void,
): ReactNode {
  return blocks.map((block, index) => {
    const key = `${keyPrefix}-${index}`;
    if (block.type === 'heading') {
      const HeadingTag = `h${block.level}` as 'h1' | 'h2' | 'h3' | 'h4' | 'h5' | 'h6';
      return <HeadingTag key={key} className={`clipboard-md-h${block.level}`}>
        {renderInlines(block.inlines, key, t, onOpenLink)}
      </HeadingTag>;
    }
    if (block.type === 'paragraph') {
      return <p key={key} className="clipboard-md-p">{renderInlines(block.inlines, key, t, onOpenLink)}</p>;
    }
    if (block.type === 'hr') {
      return <hr key={key} className="clipboard-md-hr" />;
    }
    if (block.type === 'code') {
      return <div key={key} className="clipboard-md-code-block">
        {block.lang && <span className="clipboard-md-code-lang">{block.lang}</span>}
        <pre><code>{block.text}</code></pre>
      </div>;
    }
    if (block.type === 'blockquote') {
      return <blockquote key={key} className="clipboard-md-quote">
        {renderBlocks(block.blocks, key, t, onOpenLink)}
      </blockquote>;
    }
    if (block.type === 'list') {
      const items = block.items.map((item, itemIdx) => {
        const itemKey = `${key}-i${itemIdx}`;
        if (item.checked !== null) {
          return <li key={itemKey} className="clipboard-md-task-item" data-checked={item.checked || undefined}>
            <span className="clipboard-md-checkbox" aria-hidden="true">{item.checked ? '✓' : ''}</span>
            <span>{renderInlines(item.inlines, itemKey, t, onOpenLink)}</span>
          </li>;
        }
        return <li key={itemKey}>{renderInlines(item.inlines, itemKey, t, onOpenLink)}</li>;
      });
      if (block.ordered) {
        return <ol key={key} className="clipboard-md-list clipboard-md-ol" start={block.start !== 1 ? block.start : undefined}>{items}</ol>;
      }
      return <ul key={key} className="clipboard-md-list clipboard-md-ul">{items}</ul>;
    }
    return <div key={key} className="clipboard-md-table-wrap">
      <table className="clipboard-md-table">
        <thead>
          <tr>
            {block.header.map((cell, colIdx) => (
              <th key={`${key}-h${colIdx}`} style={block.alignments[colIdx] ? { textAlign: block.alignments[colIdx]! } : undefined}>
                {renderInlines(cell, `${key}-h${colIdx}`, t, onOpenLink)}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {block.rows.map((row, rowIdx) => (
            <tr key={`${key}-r${rowIdx}`}>
              {row.map((cell, colIdx) => (
                <td key={`${key}-r${rowIdx}-c${colIdx}`} style={block.alignments[colIdx] ? { textAlign: block.alignments[colIdx]! } : undefined}>
                  {renderInlines(cell, `${key}-r${rowIdx}-c${colIdx}`, t, onOpenLink)}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>;
  });
}

export function ClipboardMarkdownPreview({
  blocks,
  onOpenLink,
  t,
}: {
  blocks: MarkdownBlock[];
  onOpenLink?: (href: string) => void;
  t: Translate;
}) {
  return <div className="clipboard-markdown-preview" data-tauri-drag-region="false">
    {renderBlocks(blocks, 'md', t, onOpenLink)}
  </div>;
}
