# Channel order

Continuation tokens for a sorted list of a channel's videos, as `order_ctoken` in
`src/client/channel.rs` builds them. Its tests hold tokens recorded from YouTube.

Fields:

- `2:0:string` Channel ID
- `15:0:embedded` Videos tab
- `10:0:embedded` Shorts tab
- `14:0:embedded` Livestreams tab

Each tab holds one field with the sort order, and in it:

- `1:0:string`: targetId for YouTube's web framework (any UUID)
- `3:1:varint` Sort order

| Tab | Field in the tab | Latest | Popular | Oldest |
|---|---|---|---|---|
| Videos | 8 | 4 | 2 | 5 |
| Shorts | 7 | 4 | 2 | 5 |
| Livestreams | 8 | 12 | 14 | 13 |

Popular videos

```json
{
  "80226972:0:embedded": {
    "2:0:string": "UCXuqSBlHAE6Xw-yeJA0Tunw",
    "3:1:base64": {
      "110:0:embedded": {
        "3:0:embedded": {
          "15:0:embedded": {
            "8:0:embedded": {
              "1:0:string": "6461d7c8-0000-2040-87aa-089e0827e420",
              "3:1:varint": 2
            }
          }
        }
      }
    }
  }
}
```

## Old tokens

YouTube used these in 2023. The tab held the target ID (`"\n$"` + any UUID) in field 2 and
the sort order (1: Latest, 2: Popular) in field 3.

Popular videos

```json
{
  "80226972:0:embedded": {
    "2:0:string": "UCXuqSBlHAE6Xw-yeJA0Tunw",
    "3:1:base64": {
      "110:0:embedded": {
        "3:0:embedded": {
          "15:0:embedded": {
            "2:0:string": "\n$6461d7c8-0000-2040-87aa-089e0827e420",
            "3:1:varint": 2
          }
        }
      }
    }
  }
}
```

Popular shorts
```json
{
  "80226972:0:embedded": {
    "2:0:string": "UCXuqSBlHAE6Xw-yeJA0Tunw",
    "3:1:base64": {
      "110:0:embedded": {
        "3:0:embedded": {
          "10:0:embedded": {
            "2:0:string": "\n$64679ffb-0000-26b3-a1bd-582429d2c794",
            "3:1:varint": 2
          }
        }
      }
    }
  }
}
```

Popular streams

```json
{
  "80226972:0:embedded": {
    "2:0:string": "UCXuqSBlHAE6Xw-yeJA0Tunw",
    "3:1:base64": {
      "110:0:embedded": {
        "3:0:embedded": {
          "14:0:embedded": {
            "2:0:string": "\n$64693069-0000-2a1e-8c7d-582429bd5ba8",
            "3:1:varint": 2
          }
        }
      }
    }
  }
}
```
