# A document opened from the terminal: design

## Intent

An agent names a document in the terminal, and reading it means finding it: the branch, the tree, the
file. Cmd+click on its path opens it, rendered, above the terminal.

## Goals

- Cmd+click (Ctrl+click on Linux) on the path of any `.md` file of the computer opens it in the
  documents pane, with the terminal in the strip below, also in a lane with nothing to review and in
  a folder that is not a git repository.
- A path starting with `/` or `~/` is taken as it is; any other is looked up from the folder the lane
  is in. It is underlined under the pointer only when the file exists.
- Show or hide the review (Cmd+D, Ctrl+Shift+D on Linux) hides the document and shows it again where
  it was left.
- A document of another repository says which one it is from.
- No document shows color for what changed, opened this way or from the tree. The dot that says a
  document of the list changed since it was last open stays.

## Non-goals

- Files other than `.md`; editing; a close button (the shortcut already hides it).
- A path a program broke with a line end of its own. One the terminal wrapped works.
- The diff of a versioned `.md` in the list of code: that is code under review and keeps its colors.

## Approaches

1. **The documents pane learns to show a file by its path (chosen).** One reader, one look, and the
   review of the lane stays.
2. A viewer of its own. It repeats the pane: links, images, diagrams, the place while scrolling.
3. Send the lane's review to the repository of the document. The review that was open is lost, and a
   file outside a repository has nowhere to go.

## Behavior

- With code to review, the document takes the documents pane and the code stays. When only one pane
  shows at a time, the documents one is brought up.
- Picking a document in the tree takes the place of the one opened from the terminal.
- A link inside it to another `.md` opens that one the same way; its images are read only from its own
  repository, or its own folder when it has none.
- While it is on screen it follows the file: a change shows within two seconds, keeping the place. If
  the file goes away, the text stays.
- A file that cannot be read says so in the pane. One over 2 MiB, or a binary one,
  is refused: half a document would look like the whole one.
- A path may have spaces when it starts with `/` or `~/`, is in quotes or escapes them. Of the ways to read one, the
  longest that exists is taken.
