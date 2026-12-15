# `scripts/node`

Thin Node to Rust bridge Workspace. Current packages:

## dot-code

Behaviour

- Extract: put the cursor anywhere in {a:string,b:string}, or on the destructured {a,b}, and it becomes interface Props {…} above the function, placed before any JSDoc on it. Inline rename starts on Props right away.
- What extract carries over: type parameters the type uses come along (Props<T>), and a type that uses a local declaration stays inside that scope. If Props is taken it becomes Props2. Comments and multi-line formatting are kept, and indentation, semicolons and line endings follow the file.
- Convert: type X = A & {…} ↔ interface X extends A {…}.
- When convert is refused: for unions, merged interfaces, declare global blocks or default exports it doesn't convert, and pressing the key shows the reason instead.
- Function toggle: ctrl+alt+cmd+f (dotCode.convertFunction) switches the innermost function around the cursor between arrow and regular form. function foo() {} ↔ const foo = () => {}, function () {} ↔ () => {} in place (callbacks, annotated or let variables), class members foo() {} ↔ foo = () => {} and object members foo() {} ↔ foo: () => {}. The cursor can be anywhere in the function, or on its const / export / key.
- What the toggle carries over: async, type parameters (a lone <T> becomes <T,> in .tsx arrows and back), parameter and return types, modifiers (readonly is dropped on methods). A body that only returns becomes a concise arrow body, with parentheses around object literals, and a concise body becomes a return statement. export default function Page() {} becomes const Page = …; export default Page. Arrows gain parentheses where a function needed none, e.g. a || (() => {}).
- When the toggle is refused: functions using their own this, arguments, super or new.target (class methods may use this and super), arrows using the enclosing ones, generators, overloads, assertion functions, accessors, constructors, decorated members, typed class properties, functions used before their definition, and named function expressions that call themselves. Pressing the key shows the reason.
- Menus: the refactors also appear in the lightbulb and the Refactor menu, like the built-in TypeScript refactors. The function toggle only lights the bulb on the function's head, before its parameter list.
- Keys: shift+alt+x extracts an interface, shift+alt+cmd+x a type alias, shift+alt+cmd+t converts, ctrl+alt+cmd+f toggles a function. All four are in the editor right-click menu and under Dot Code in Keyboard Shortcuts.
- Case transforms: dotCode.transformTo{Camel,Kebab,Pascal,Snake,Title}case, Lowercase and Uppercase convert each selection, otherwise the word beside the cursor, otherwise the line. The words behind the last transform are remembered, so someThing lowered to something comes back as SomeThing. args.target picks where: editor (default, multi-cursor, one undo step), input (explorer rename, search, find, quick open) or fileName (only the part before the first extension; an empty selection converts the whole name). Inputs go through the clipboard, which is restored afterwards (text only). Embedded inputs like SCM and chat keep VS Code's built-in transforms.
- Next problem: ctrl+alt+cmd+e (dotCode.nextProblem) moves the cursor to the next error or warning after it in the current file, without opening the problem peek. After the last one in the file it continues with the next file in the workspace that has problems, and wraps around after the last file. The status bar shows Problem X of Y, counted across the workspace. VS Code only knows the problems of open files, so dotCode.problems.commands (e.g. ["bun check", "bun run ox"], run in dotCode.problems.cwd) lists the rest: the commands run whenever the next stop is not a problem VS Code already shows in the current file, and every file:line:column in their output marked as an error or warning counts.
- Settings: dotCode.typescript.extract.name (supports ${name}, e.g. ${name}Props gives TestProps), .export (never / always / inherit), .rename, and dotCode.server.path.

Architecture

- scripts/rust/crates/dot-code/ (Rust workspace members):
  - case: case conversion (heck) behind dotCode/transformCase, with memory of the last transform's words. Dots, slashes and other punctuation stay in place.
  - core: the Feature trait plus the Action and Edit types. It knows nothing about LSP.
  - typescript: the refactors, built on oxc. The file is parsed once per request.
  - workspace: next/previous file in Explorer order (ICU4X collation, files.exclude) and package manager detection.
  - server: the LSP binary. It handles incremental document sync, UTF-16 positions, settings and the dotCode/siblingFile, dotCode/packageManager and dotCode/transformCase requests.
- scripts/node/packages/dot-code: thin TS client that starts the server, restarts it after crashes, passes settings through, and triggers the rename. The language client is a separate bundle (dist/client.js) loaded right after activation.
- Adding a feature: implement Feature, add it to features() in server/src/lib.rs, and add its language to LANGUAGES in src/lib/constants.ts if it's a new one.

Build and install

```sh
bun run deploy builds both binaries                                            # (about 23 s, 1.8 MB vsix)
```

```sh
bun run deploy -- --remote                                                      # Archie also installs it on Archie.
```

```
bun run build -- --host                                                          # Builds only for the current machine.
```

- **Cross-compiling:** Rust's own linker produces the static Linux binary, so no zig is needed.
- **Script name:** it's deploy rather than install, because a script named install would run on every bun install.

## dotfmt

VS Code formatter for every dotfmt language, bundling the `dotfmt` binary from scripts/rust/crates/dotfmt/. It formats via `--editor`, reads the language status from `--explain`, and only speaks up when dotfmt itself fails. See [packages/dotfmt](packages/dotfmt/README.md).

## pptx-viewer

[PowerPoint Viewer](packages/pptx-viewer/README.md) opens `.pptx` files in a slide editor backed by Rust and WebAssembly.
