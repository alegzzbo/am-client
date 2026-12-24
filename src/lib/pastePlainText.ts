import { Fragment, Slice, type Node as PmNode, type Schema } from "@tiptap/pm/model";

/**
 * Converts clipboard plain text into a ProseMirror Slice preserving single line breaks
 * (`hardBreak` when supported by the schema) and paragraph breaks (`\n\n`), without HTML parsing.
 */
export function plainTextToSlice(text: string, schema: Schema): Slice {
  const normalized = text.replace(/\r\n?/g, "\n");
  const paragraphType = schema.nodes.paragraph;
  const hardBreakType = schema.nodes.hardBreak;

  const blockTexts = hardBreakType
    ? normalized.split(/\n{2,}/)
    : normalized.split("\n");

  const paragraphs: PmNode[] = blockTexts.map((block) => {
    const inline: PmNode[] = [];
    if (hardBreakType) {
      const lines = block.split("\n");
      lines.forEach((line, index) => {
        if (index > 0) {
          inline.push(hardBreakType.create());
        }
        if (line.length > 0) {
          inline.push(schema.text(line));
        }
      });
    } else if (block.length > 0) {
      inline.push(schema.text(block));
    }
    return paragraphType.create(null, inline);
  });

  return new Slice(Fragment.fromArray(paragraphs), 1, 1);
}
