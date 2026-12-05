# Making the Milvus collection by hand

Figy Atlas creates its own collection. You should not need this page.

You need it when **your credentials can connect but not create** — the case
that sends people here is Zilliz Cloud answering the first write with:

```
PrivilegeCreateCollection: permission deny to db_… in the `default` database
```

Two different things produce that, and they want opposite fixes, so find
out which one you have before building anything by hand.

1. **You are in the wrong database.** A Zilliz serverless cluster's
   credentials have rights over the cluster's own database and none over
   `default`, and connecting without naming one lands in `default` every
   time. Fill in **Settings → Atlas → Milvus → Database**. Press **Test
   connection** first: it lists the databases that are actually on your
   server, so you can read the name rather than guess it. **If this is your
   problem, stop here** — the rest of this page is unnecessary.
2. **Your key is not allowed to create collections**, whichever database it
   is in: a read-only or restricted-role API key, or a plan where
   collections are made in the console. Then either get a read-write key —
   or the cluster's username and password, which the panel now takes — or
   build the collection once by hand, from this page, with something that
   does have the right.

Everything below describes one collection. Make it once; Figy Atlas finds
it and writes into it from then on.

---

## The one thing to get right

**The `text_sparse` field is written by Milvus, never by Figy Atlas.** It
is the output of a BM25 function over `text`, which is why `text` carries
an analyzer. Build that pair wrong — no function, no analyzer, or the
function pointed at the wrong field — and nothing fails at setup. Indexing
succeeds, and every search returns half the results it should, quietly, for
ever, because the keyword half of the hybrid query is matching against a
vector nobody filled in.

This is also why **the Zilliz web console may not be enough**. A BM25
function and `enable_analyzer` are not fields in a form, and a console that
cannot express them will let you build a collection that looks right and is
not. Use the Python below, or the REST API, and check it afterwards.

---

## What to build

Collection name: whatever is in **Settings → Atlas → Milvus → Collection**.
The default is `figy_atlas`.

### Fields

| Field | Type | Parameters |
|---|---|---|
| `id` | VarChar | `max_length` 32, **primary key**, not auto |
| `workspace` | VarChar | `max_length` 256, **partition key** |
| `path` | VarChar | `max_length` 1024 |
| `symbol` | VarChar | `max_length` 256 |
| `kind` | VarChar | `max_length` 256 |
| `lang` | VarChar | `max_length` 256 |
| `start_line` | Int32 | |
| `end_line` | Int32 | |
| `text` | VarChar | `max_length` 65535, **`enable_analyzer` true** |
| `text_sparse` | SparseFloatVector | **function output — do not write to it** |
| `dense` | FloatVector | `dim` = your embedding model's width |

Every field is required and Figy Atlas writes all of them except
`text_sparse`.

`id` is `sha256(path ‖ symbol ‖ line ‖ text)` truncated to 32 hex
characters. It is deterministic, and the index `upsert`s on it: re-indexing
a file replaces its rows rather than adding a second copy.

`workspace` is the partition key because one collection holds every project
you index. Leave it out and projects still work, but Milvus stops keeping
them physically apart and every search reads all of them.

### The function

| | |
|---|---|
| Name | `atlas_bm25` |
| Type | BM25 |
| Input | `text` |
| Output | `text_sparse` |

### Indexes

| Field | Index | Metric | Params |
|---|---|---|---|
| `dense` | `HNSW` | `COSINE` | defaults are fine |
| `text_sparse` | `SPARSE_INVERTED_INDEX` | `BM25` | `inverted_index_algo`: `DAAT_MAXSCORE` |

`COSINE` is not interchangeable with `L2` or `IP` here: Figy Atlas
normalises every vector before sending it, on the assumption that cosine is
what compares them.

### Finding `dim`

The width belongs to the embedding model, not to you, and a collection
built at the wrong one has to be dropped and rebuilt.

In **Settings → Atlas → Embeddings**, press **Test and read dimensions**.
It embeds one word, costs a fraction of a cent, and the number it comes
back with is the number to use. `text-embedding-3-small` is 1536 and
`text-embedding-3-large` is 3072, but read it rather than trusting that —
the whole reason that button exists is that a table of model widths goes
stale.

---

## Doing it with pymilvus

```python
# pip install "pymilvus>=2.5"
from pymilvus import MilvusClient, DataType, Function, FunctionType

URI = "https://in03-….serverless.aws-eu-central-1.cloud.zilliz.com"
TOKEN = "…"            # an API key, or "username:password"
DATABASE = "…"         # what Test connection listed; omit for the default
COLLECTION = "figy_atlas"
DIM = 1536             # what "Test and read dimensions" answered

client = MilvusClient(uri=URI, token=TOKEN, db_name=DATABASE)

schema = MilvusClient.create_schema(auto_id=False, enable_dynamic_field=False)
schema.add_field("id", DataType.VARCHAR, max_length=32, is_primary=True)
schema.add_field("workspace", DataType.VARCHAR, max_length=256, is_partition_key=True)
schema.add_field("path", DataType.VARCHAR, max_length=1024)
schema.add_field("symbol", DataType.VARCHAR, max_length=256)
schema.add_field("kind", DataType.VARCHAR, max_length=256)
schema.add_field("lang", DataType.VARCHAR, max_length=256)
schema.add_field("start_line", DataType.INT32)
schema.add_field("end_line", DataType.INT32)

# The analyzer is what makes the BM25 function below legal.
schema.add_field("text", DataType.VARCHAR, max_length=65535, enable_analyzer=True)
# Milvus fills this one. Nothing ever writes to it.
schema.add_field("text_sparse", DataType.SPARSE_FLOAT_VECTOR)
schema.add_field("dense", DataType.FLOAT_VECTOR, dim=DIM)

schema.add_function(
    Function(
        name="atlas_bm25",
        function_type=FunctionType.BM25,
        input_field_names=["text"],
        output_field_names=["text_sparse"],
    )
)

index_params = client.prepare_index_params()
index_params.add_index(field_name="dense", index_type="HNSW", metric_type="COSINE")
index_params.add_index(
    field_name="text_sparse",
    index_type="SPARSE_INVERTED_INDEX",
    metric_type="BM25",
    params={"inverted_index_algo": "DAAT_MAXSCORE"},
)

client.create_collection(COLLECTION, schema=schema, index_params=index_params)
client.load_collection(COLLECTION)

print(client.describe_collection(COLLECTION))
```

Run it once. It is not idempotent — on a second run Milvus refuses a
collection that already exists, which is the right answer.

---

## Checking it before you spend anything

Read the `describe_collection` output, or the console, for three things
that a successful create does not guarantee:

- **`text_sparse` is listed as a function output**, not as an ordinary
  field. If the function is missing, the collection is still valid and the
  keyword half of every search is dead.
- **`text` has an analyzer.** Without it the function cannot have been
  created, whatever the create call returned.
- **`dense` has the dimension your model actually emits.** Wrong here means
  dropping the collection, not fixing it.

Then, in Figy Atlas:

1. **Test connection** — it should name your collection as already there.
2. **Create collection** — it should say it *was already there, loaded, and
   left exactly as it was.* That button never drops or rebuilds anything,
   so it is safe to press against a collection you built yourself, and it
   is the quickest confirmation that Figy Atlas is looking where you built
   it.
3. **Embed and store.** The first run will say what it cost.

If a run later reports that it is rebuilding, that is the model or the
width having changed since the last index — see `run::rebuild_needed`. It
clears the workspace's rows and re-embeds, which is correct and is not
free.

---

## Where this is defined, if this page and the code disagree

`src-tauri/src/agent/atlas/store.rs` — `schema()` and `indexes()`. The code
is the truth; this page is a transcription of it, and a transcription can
go stale. The server version has to be **2.5.0 or newer**, which Figy Atlas
checks at connect: BM25 functions do not exist before it.
