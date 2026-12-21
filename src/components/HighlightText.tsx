import { splitTextForHighlight } from "../lib/searchUtils";

interface HighlightTextProps {
  text: string;
  terms: string[];
}

export function HighlightText({ text, terms }: HighlightTextProps) {
  if (!terms || terms.length === 0) {
    return <>{text}</>;
  }
  const segments = splitTextForHighlight(text, terms);
  return (
    <>
      {segments.map((seg, idx) =>
        seg.highlighted ? (
          <mark
            key={idx}
            className="rounded-xs bg-amber-400/35 px-0.5 text-amber-100"
          >
            {seg.text}
          </mark>
        ) : (
          <span key={idx}>{seg.text}</span>
        ),
      )}
    </>
  );
}
