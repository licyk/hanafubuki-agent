# Reading time

This Wasm plugin estimates how many whole minutes it takes to read a passage.
Its manifest defines the **Reading pace** choice in the Agent's settings and
the order of the result fields. The guest receives the selected pace in
`apply` and returns one JSON object from `estimate`.

From this directory (Rust and the Agent CLI required):

```sh
rustup target add wasm32-unknown-unknown
cargo build --locked --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/reading_time.wasm package/reading-time.wasm
hanafubuki-agent plugins validate package --run
hanafubuki-agent plugins add package
```

Open `/plugins` in the TUI, select **reading-time**, press `o` and choose
**brisk**. Ask the model to use `reading-time__estimate` on “one two three”.
The tool result shows `minutes = 1`, `words = 3`, `pace = 250` in that order.
The default **careful** pace is 150 words per minute. The same setting can be
changed from the CLI:

```sh
hanafubuki-agent plugins settings reading-time@local --set '{"pace":"brisk"}'
```

The pre-tool hook rejects an empty passage. After a successful estimate, the
post-tool hook adds a reminder about units to the model's next request.
The continuation hook illustrates a separate case: if the **first sampling
step** answers with just `Reading time: 2`, it requests a revision with the
unit. A later step is free to finish.
