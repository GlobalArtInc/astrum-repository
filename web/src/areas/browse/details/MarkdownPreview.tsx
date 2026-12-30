import { createElement, type ReactNode } from 'react';
import styles from './Markdown.module.css';
import { type Block, type Inline, parseMarkdown } from './markdown';

interface MarkdownProps {
  source: string;
}

function renderInline(nodes: Inline[], prefix: string): ReactNode[] {
  return nodes.map((node, index) => {
    const key = `${prefix}-${index}`;
    switch (node.kind) {
      case 'text':
        return node.text;
      case 'codeSpan':
        return <code key={key}>{node.text}</code>;
      case 'link':
        return (
          <a key={key} href={node.href} target="_blank" rel="noopener noreferrer nofollow">
            {renderInline(node.children, key)}
          </a>
        );
      case 'break':
        return <br key={key} />;
      default:
        return createElement(node.kind, { key }, renderInline(node.children, key));
    }
  });
}

function render(items: Block[], prefix: string): ReactNode[] {
  return items.map((block, index) => {
    const key = `${prefix}-${index}`;
    switch (block.kind) {
      case 'heading':
        return createElement(
          `h${Math.min(block.level + 2, 6)}`,
          { key, 'data-level': block.level },
          renderInline(block.children, key),
        );
      case 'paragraph':
        return <p key={key}>{renderInline(block.children, key)}</p>;
      case 'code':
        return (
          <pre key={key} data-language={block.language || undefined}>
            <code>{block.text}</code>
          </pre>
        );
      case 'quote':
        return <blockquote key={key}>{render(block.blocks, key)}</blockquote>;
      case 'list': {
        const items = block.items.map((item, position) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: list items have no identity of their own
          <li key={`${key}-${position}`}>{render(item, `${key}-${position}`)}</li>
        ));
        return block.ordered ? (
          <ol key={key} start={block.start === 1 ? undefined : block.start}>
            {items}
          </ol>
        ) : (
          <ul key={key}>{items}</ul>
        );
      }
      case 'table':
        return (
          <div key={key} className={styles.tableWrap}>
            <table>
              <thead>
                <tr>
                  {block.head.map((cell, column) => (
                    // biome-ignore lint/suspicious/noArrayIndexKey: columns are positional
                    <th key={column}>{renderInline(cell, `${key}-h${column}`)}</th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {block.rows.map((row, line) => (
                  // biome-ignore lint/suspicious/noArrayIndexKey: rows are positional
                  <tr key={line}>
                    {row.map((cell, column) => (
                      // biome-ignore lint/suspicious/noArrayIndexKey: columns are positional
                      <td key={column}>{renderInline(cell, `${key}-${line}-${column}`)}</td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        );
      default:
        return <hr key={key} />;
    }
  });
}

export function Markdown({ source }: MarkdownProps) {
  return <div className={styles.markdown}>{render(parseMarkdown(source), 'b')}</div>;
}
