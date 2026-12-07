/**
 * Program IDL in camelCase format in order to be used in JS/TS.
 *
 * Note that this is only a type helper and is not the actual IDL. The original
 * IDL can be found at `target/idl/shadow.json`.
 */
export type Shadow = {
  "address": "7FKuKJfqQEKLg4zGBaj2XL4nfA62Y8pMfsTgZJjLHvuq",
  "metadata": {
    "name": "shadow",
    "version": "0.1.0",
    "spec": "0.1.0",
    "description": "Shadow: Back or Fade an index of Phoenix perp traders"
  },
  "instructions": [
    {
      "name": "claim",
      "docs": [
        "Pays matched payout plus refund. One claim per position."
      ],
      "discriminator": [
        62,
        198,
        214,
        193,
        213,
        159,
        108,
        210
      ],
      "accounts": [
        {
          "name": "owner",
          "signer": true,
          "relations": [
            "position"
          ]
        },
        {
          "name": "config",
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  99,
                  111,
                  110,
                  102,
                  105,
                  103
                ]
              }
            ]
          }
        },
        {
          "name": "round",
          "writable": true,
          "relations": [
            "position"
          ]
        },
        {
          "name": "position",
          "writable": true
        },
        {
          "name": "usdcMint"
        },
        {
          "name": "ownerToken",
          "writable": true
        },
        {
          "name": "vault",
          "writable": true
        },
        {
          "name": "tokenProgram",
          "address": "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"
        }
      ],
      "args": []
    },
    {
      "name": "claimCombo",
      "docs": [
        "Pays matched payout plus refund of a combo position. One claim per position."
      ],
      "discriminator": [
        201,
        231,
        104,
        81,
        123,
        31,
        200,
        3
      ],
      "accounts": [
        {
          "name": "owner",
          "signer": true,
          "relations": [
            "position"
          ]
        },
        {
          "name": "config",
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  99,
                  111,
                  110,
                  102,
                  105,
                  103
                ]
              }
            ]
          }
        },
        {
          "name": "round",
          "writable": true,
          "relations": [
            "position"
          ]
        },
        {
          "name": "position",
          "writable": true
        },
        {
          "name": "usdcMint"
        },
        {
          "name": "ownerToken",
          "writable": true
        },
        {
          "name": "vault",
          "writable": true
        },
        {
          "name": "tokenProgram",
          "address": "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"
        }
      ],
      "args": []
    },
    {
      "name": "createIndex",
      "docs": [
        "Admin creates an index. Members are informational (at most 10)."
      ],
      "discriminator": [
        205,
        71,
        124,
        117,
        143,
        136,
        104,
        192
      ],
      "accounts": [
        {
          "name": "admin",
          "writable": true,
          "signer": true
        },
        {
          "name": "config",
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  99,
                  111,
                  110,
                  102,
                  105,
                  103
                ]
              }
            ]
          }
        },
        {
          "name": "index",
          "writable": true,
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  105,
                  110,
                  100,
                  101,
                  120
                ]
              },
              {
                "kind": "arg",
                "path": "id"
              }
            ]
          }
        },
        {
          "name": "systemProgram",
          "address": "11111111111111111111111111111111"
        }
      ],
      "args": [
        {
          "name": "id",
          "type": "u64"
        },
        {
          "name": "members",
          "type": {
            "vec": "pubkey"
          }
        }
      ]
    },
    {
      "name": "deposit",
      "docs": [
        "Deposit test USDC on one side before start_ts."
      ],
      "discriminator": [
        242,
        35,
        198,
        137,
        82,
        225,
        242,
        182
      ],
      "accounts": [
        {
          "name": "owner",
          "writable": true,
          "signer": true
        },
        {
          "name": "config",
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  99,
                  111,
                  110,
                  102,
                  105,
                  103
                ]
              }
            ]
          }
        },
        {
          "name": "round",
          "writable": true
        },
        {
          "name": "position",
          "writable": true
        },
        {
          "name": "usdcMint"
        },
        {
          "name": "ownerToken",
          "writable": true
        },
        {
          "name": "vault",
          "writable": true
        },
        {
          "name": "tokenProgram",
          "address": "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"
        },
        {
          "name": "systemProgram",
          "address": "11111111111111111111111111111111"
        }
      ],
      "args": [
        {
          "name": "side",
          "type": {
            "defined": {
              "name": "side"
            }
          }
        },
        {
          "name": "amount",
          "type": "u64"
        }
      ]
    },
    {
      "name": "depositCombo",
      "docs": [
        "Deposit test USDC on one side of a combo round before start_ts."
      ],
      "discriminator": [
        229,
        166,
        153,
        49,
        210,
        103,
        14,
        221
      ],
      "accounts": [
        {
          "name": "owner",
          "writable": true,
          "signer": true
        },
        {
          "name": "config",
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  99,
                  111,
                  110,
                  102,
                  105,
                  103
                ]
              }
            ]
          }
        },
        {
          "name": "round",
          "writable": true
        },
        {
          "name": "position",
          "writable": true
        },
        {
          "name": "usdcMint"
        },
        {
          "name": "ownerToken",
          "writable": true
        },
        {
          "name": "vault",
          "writable": true
        },
        {
          "name": "tokenProgram",
          "address": "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"
        },
        {
          "name": "systemProgram",
          "address": "11111111111111111111111111111111"
        }
      ],
      "args": [
        {
          "name": "side",
          "type": {
            "defined": {
              "name": "side"
            }
          }
        },
        {
          "name": "amount",
          "type": "u64"
        }
      ]
    },
    {
      "name": "expireComboRound",
      "docs": [
        "Anyone: full refunds when the round cannot settle (ring passed, or 24 h",
        "after end_ts with the feed short of end_ts). Not blocked by pause."
      ],
      "discriminator": [
        22,
        17,
        47,
        24,
        215,
        210,
        65,
        212
      ],
      "accounts": [
        {
          "name": "feed",
          "writable": true,
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  102,
                  101,
                  101,
                  100
                ]
              }
            ]
          }
        },
        {
          "name": "round",
          "writable": true
        }
      ],
      "args": []
    },
    {
      "name": "expireRound",
      "docs": [
        "Exit path when post_step stops: refunds every deposit of a round whose",
        "start (or end) value is still missing EXPIRE_AFTER_SECS after start_ts",
        "(or end_ts). Permissionless and not blocked by pause."
      ],
      "discriminator": [
        238,
        222,
        71,
        141,
        104,
        222,
        76,
        248
      ],
      "accounts": [
        {
          "name": "index",
          "writable": true,
          "relations": [
            "round"
          ]
        },
        {
          "name": "round",
          "writable": true
        }
      ],
      "args": []
    },
    {
      "name": "faucet",
      "docs": [
        "Mints up to FAUCET_MAX test USDC to any token account of the test mint."
      ],
      "discriminator": [
        0,
        98,
        59,
        30,
        144,
        142,
        113,
        12
      ],
      "accounts": [
        {
          "name": "user",
          "signer": true
        },
        {
          "name": "config",
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  99,
                  111,
                  110,
                  102,
                  105,
                  103
                ]
              }
            ]
          }
        },
        {
          "name": "usdcMint",
          "writable": true
        },
        {
          "name": "to",
          "writable": true
        },
        {
          "name": "tokenProgram",
          "address": "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"
        }
      ],
      "args": [
        {
          "name": "amount",
          "type": "u64"
        }
      ]
    },
    {
      "name": "initConfig",
      "docs": [
        "Creates config, the test-USDC mint and the vault. The payer becomes admin."
      ],
      "discriminator": [
        23,
        235,
        115,
        232,
        168,
        96,
        1,
        231
      ],
      "accounts": [
        {
          "name": "admin",
          "writable": true,
          "signer": true
        },
        {
          "name": "config",
          "writable": true,
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  99,
                  111,
                  110,
                  102,
                  105,
                  103
                ]
              }
            ]
          }
        },
        {
          "name": "usdcMint",
          "writable": true,
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  117,
                  115,
                  100,
                  99,
                  95,
                  109,
                  105,
                  110,
                  116
                ]
              }
            ]
          }
        },
        {
          "name": "vault",
          "writable": true,
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  118,
                  97,
                  117,
                  108,
                  116
                ]
              }
            ]
          }
        },
        {
          "name": "tokenProgram",
          "address": "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"
        },
        {
          "name": "systemProgram",
          "address": "11111111111111111111111111111111"
        }
      ],
      "args": [
        {
          "name": "keeper",
          "type": "pubkey"
        }
      ]
    },
    {
      "name": "initFeed",
      "docs": [
        "Admin creates the shared combo feed (PDA `[\"feed\"]`, zero-copy, about 9.4 KB)."
      ],
      "discriminator": [
        203,
        50,
        143,
        146,
        170,
        34,
        46,
        93
      ],
      "accounts": [
        {
          "name": "admin",
          "writable": true,
          "signer": true
        },
        {
          "name": "config",
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  99,
                  111,
                  110,
                  102,
                  105,
                  103
                ]
              }
            ]
          }
        },
        {
          "name": "feed",
          "writable": true,
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  102,
                  101,
                  101,
                  100
                ]
              }
            ]
          }
        },
        {
          "name": "systemProgram",
          "address": "11111111111111111111111111111111"
        }
      ],
      "args": []
    },
    {
      "name": "openComboRound",
      "docs": [
        "Anyone opens a combo round; the payer pays rent. `members`: 5..=10 universe",
        "slots, strictly increasing. Step-aligned start in the future (at most 1 h",
        "ahead), duration a multiple of 60 in [300, 1200]. Blocked by pause."
      ],
      "discriminator": [
        56,
        184,
        157,
        108,
        107,
        195,
        52,
        3
      ],
      "accounts": [
        {
          "name": "payer",
          "writable": true,
          "signer": true
        },
        {
          "name": "config",
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  99,
                  111,
                  110,
                  102,
                  105,
                  103
                ]
              }
            ]
          }
        },
        {
          "name": "feed",
          "writable": true,
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  102,
                  101,
                  101,
                  100
                ]
              }
            ]
          }
        },
        {
          "name": "round",
          "writable": true,
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  99,
                  111,
                  109,
                  98,
                  111
                ]
              },
              {
                "kind": "arg",
                "path": "members"
              },
              {
                "kind": "arg",
                "path": "startTs"
              }
            ]
          }
        },
        {
          "name": "systemProgram",
          "address": "11111111111111111111111111111111"
        }
      ],
      "args": [
        {
          "name": "members",
          "type": "bytes"
        },
        {
          "name": "startTs",
          "type": "i64"
        },
        {
          "name": "durationSecs",
          "type": "u32"
        }
      ]
    },
    {
      "name": "openRound",
      "docs": [
        "Keeper opens a round: step-aligned start in the future,",
        "end = start + duration_secs (a multiple of 60 in [300, 86_400])."
      ],
      "discriminator": [
        66,
        235,
        123,
        240,
        8,
        35,
        185,
        159
      ],
      "accounts": [
        {
          "name": "keeper",
          "writable": true,
          "signer": true
        },
        {
          "name": "config",
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  99,
                  111,
                  110,
                  102,
                  105,
                  103
                ]
              }
            ]
          }
        },
        {
          "name": "index",
          "writable": true
        },
        {
          "name": "round",
          "writable": true,
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  114,
                  111,
                  117,
                  110,
                  100
                ]
              },
              {
                "kind": "account",
                "path": "index"
              },
              {
                "kind": "arg",
                "path": "startTs"
              }
            ]
          }
        },
        {
          "name": "systemProgram",
          "address": "11111111111111111111111111111111"
        }
      ],
      "args": [
        {
          "name": "startTs",
          "type": "i64"
        },
        {
          "name": "durationSecs",
          "type": "u32"
        }
      ]
    },
    {
      "name": "pause",
      "docs": [
        "Admin sets the pause flag. Paused blocks deposit and post_step."
      ],
      "discriminator": [
        211,
        22,
        221,
        251,
        74,
        121,
        193,
        47
      ],
      "accounts": [
        {
          "name": "admin",
          "signer": true
        },
        {
          "name": "config",
          "writable": true,
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  99,
                  111,
                  110,
                  102,
                  105,
                  103
                ]
              }
            ]
          }
        }
      ],
      "args": [
        {
          "name": "paused",
          "type": "bool"
        }
      ]
    },
    {
      "name": "postFeed",
      "docs": [
        "Keeper posts one feed step: prices and every universe trader's weights.",
        "Same input rules as post_step. Blocked by pause."
      ],
      "discriminator": [
        155,
        152,
        108,
        152,
        92,
        6,
        5,
        216
      ],
      "accounts": [
        {
          "name": "keeper",
          "signer": true
        },
        {
          "name": "config",
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  99,
                  111,
                  110,
                  102,
                  105,
                  103
                ]
              }
            ]
          }
        },
        {
          "name": "feed",
          "writable": true,
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  102,
                  101,
                  101,
                  100
                ]
              }
            ]
          }
        }
      ],
      "args": [
        {
          "name": "stepTs",
          "type": "i64"
        },
        {
          "name": "prices",
          "type": {
            "array": [
              "u64",
              3
            ]
          }
        },
        {
          "name": "publishTimes",
          "type": {
            "array": [
              "i64",
              3
            ]
          }
        },
        {
          "name": "weights",
          "type": {
            "array": [
              {
                "array": [
                  "i32",
                  3
                ]
              },
              20
            ]
          }
        }
      ]
    },
    {
      "name": "postStep",
      "docs": [
        "Keeper posts one step. The program applies lag, clip and the combined limit."
      ],
      "discriminator": [
        185,
        128,
        237,
        111,
        74,
        3,
        158,
        240
      ],
      "accounts": [
        {
          "name": "keeper",
          "signer": true
        },
        {
          "name": "config",
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  99,
                  111,
                  110,
                  102,
                  105,
                  103
                ]
              }
            ]
          }
        },
        {
          "name": "index",
          "writable": true
        }
      ],
      "args": [
        {
          "name": "stepTs",
          "type": "i64"
        },
        {
          "name": "observedWeights",
          "type": {
            "array": [
              "i32",
              3
            ]
          }
        },
        {
          "name": "prices",
          "type": {
            "array": [
              "u64",
              3
            ]
          }
        },
        {
          "name": "publishTimes",
          "type": {
            "array": [
              "i64",
              3
            ]
          }
        }
      ]
    },
    {
      "name": "setUniverse",
      "docs": [
        "Admin sets the universe (5..=20 distinct traders). Refused while any combo",
        "round is Open or Live. Clears the feed ring."
      ],
      "discriminator": [
        184,
        182,
        250,
        89,
        86,
        216,
        4,
        117
      ],
      "accounts": [
        {
          "name": "admin",
          "signer": true
        },
        {
          "name": "config",
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  99,
                  111,
                  110,
                  102,
                  105,
                  103
                ]
              }
            ]
          }
        },
        {
          "name": "feed",
          "writable": true,
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  102,
                  101,
                  101,
                  100
                ]
              }
            ]
          }
        }
      ],
      "args": [
        {
          "name": "traders",
          "type": {
            "vec": "pubkey"
          }
        }
      ]
    },
    {
      "name": "settleComboRound",
      "docs": [
        "Anyone, after end_ts: replays every step of the round from the feed ring."
      ],
      "discriminator": [
        26,
        233,
        108,
        57,
        169,
        201,
        57,
        51
      ],
      "accounts": [
        {
          "name": "feed",
          "writable": true,
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  102,
                  101,
                  101,
                  100
                ]
              }
            ]
          }
        },
        {
          "name": "round",
          "writable": true
        }
      ],
      "args": []
    },
    {
      "name": "settleRound",
      "docs": [
        "Stores the end value (captured by post_step at end_ts) and final return.",
        "Permissionless."
      ],
      "discriminator": [
        40,
        101,
        18,
        1,
        31,
        129,
        52,
        77
      ],
      "accounts": [
        {
          "name": "index",
          "writable": true,
          "relations": [
            "round"
          ]
        },
        {
          "name": "round",
          "writable": true
        }
      ],
      "args": []
    },
    {
      "name": "startComboRound",
      "docs": [
        "Anyone, at or after start_ts: fixes matched_total (one side empty: refund-only)."
      ],
      "discriminator": [
        28,
        222,
        100,
        95,
        9,
        35,
        223,
        87
      ],
      "accounts": [
        {
          "name": "feed",
          "writable": true,
          "pda": {
            "seeds": [
              {
                "kind": "const",
                "value": [
                  102,
                  101,
                  101,
                  100
                ]
              }
            ]
          }
        },
        {
          "name": "round",
          "writable": true
        }
      ],
      "args": []
    },
    {
      "name": "startRound",
      "docs": [
        "Fixes matched_total and the start value (captured by post_step at start_ts).",
        "Permissionless."
      ],
      "discriminator": [
        144,
        144,
        43,
        7,
        193,
        42,
        217,
        215
      ],
      "accounts": [
        {
          "name": "index",
          "writable": true,
          "relations": [
            "round"
          ]
        },
        {
          "name": "round",
          "writable": true
        }
      ],
      "args": []
    }
  ],
  "accounts": [
    {
      "name": "comboPosition",
      "discriminator": [
        161,
        237,
        242,
        182,
        20,
        33,
        91,
        214
      ]
    },
    {
      "name": "comboRound",
      "discriminator": [
        45,
        33,
        39,
        199,
        220,
        59,
        107,
        162
      ]
    },
    {
      "name": "config",
      "discriminator": [
        155,
        12,
        170,
        224,
        30,
        250,
        204,
        130
      ]
    },
    {
      "name": "feed",
      "discriminator": [
        69,
        191,
        16,
        227,
        132,
        187,
        84,
        227
      ]
    },
    {
      "name": "indexAccount",
      "discriminator": [
        74,
        51,
        72,
        131,
        206,
        181,
        217,
        145
      ]
    },
    {
      "name": "position",
      "discriminator": [
        170,
        188,
        143,
        228,
        122,
        64,
        247,
        208
      ]
    },
    {
      "name": "round",
      "discriminator": [
        87,
        127,
        165,
        51,
        73,
        78,
        116,
        174
      ]
    }
  ],
  "events": [
    {
      "name": "claimed",
      "discriminator": [
        217,
        192,
        123,
        72,
        108,
        150,
        248,
        33
      ]
    },
    {
      "name": "comboClaimed",
      "discriminator": [
        203,
        203,
        119,
        224,
        11,
        83,
        180,
        150
      ]
    },
    {
      "name": "comboDeposited",
      "discriminator": [
        20,
        133,
        70,
        16,
        209,
        214,
        121,
        151
      ]
    },
    {
      "name": "comboExpired",
      "discriminator": [
        152,
        89,
        118,
        228,
        254,
        218,
        15,
        204
      ]
    },
    {
      "name": "comboOpened",
      "discriminator": [
        57,
        139,
        240,
        192,
        168,
        206,
        180,
        26
      ]
    },
    {
      "name": "comboSettled",
      "discriminator": [
        98,
        35,
        128,
        90,
        48,
        4,
        59,
        152
      ]
    },
    {
      "name": "comboStarted",
      "discriminator": [
        219,
        149,
        232,
        86,
        184,
        204,
        115,
        58
      ]
    },
    {
      "name": "deposited",
      "discriminator": [
        111,
        141,
        26,
        45,
        161,
        35,
        100,
        57
      ]
    },
    {
      "name": "feedPosted",
      "discriminator": [
        115,
        3,
        90,
        181,
        201,
        151,
        232,
        205
      ]
    },
    {
      "name": "roundExpired",
      "discriminator": [
        93,
        120,
        89,
        173,
        92,
        124,
        70,
        38
      ]
    },
    {
      "name": "roundOpened",
      "discriminator": [
        99,
        173,
        228,
        72,
        142,
        57,
        109,
        178
      ]
    },
    {
      "name": "roundSettled",
      "discriminator": [
        249,
        225,
        66,
        54,
        157,
        200,
        234,
        222
      ]
    },
    {
      "name": "roundStarted",
      "discriminator": [
        180,
        209,
        2,
        244,
        238,
        48,
        170,
        120
      ]
    },
    {
      "name": "stepPosted",
      "discriminator": [
        159,
        60,
        217,
        158,
        220,
        4,
        180,
        226
      ]
    },
    {
      "name": "universeSet",
      "discriminator": [
        214,
        112,
        121,
        237,
        76,
        79,
        180,
        85
      ]
    }
  ],
  "errors": [
    {
      "code": 6000,
      "name": "notKeeper",
      "msg": "signer is not the configured keeper"
    },
    {
      "code": 6001,
      "name": "notAdmin",
      "msg": "signer is not the configured admin"
    },
    {
      "code": 6002,
      "name": "paused",
      "msg": "program is paused"
    },
    {
      "code": 6003,
      "name": "faucetAmount",
      "msg": "faucet amount must be in 1..=FAUCET_MAX (1,000 USDC)"
    },
    {
      "code": 6004,
      "name": "tooManyMembers",
      "msg": "index has more than MAX_MEMBERS (10) members"
    },
    {
      "code": 6005,
      "name": "notStepAligned",
      "msg": "timestamp is not a positive multiple of STEP_SECS"
    },
    {
      "code": 6006,
      "name": "stepNotAfterLast",
      "msg": "step_ts must be greater than the last step"
    },
    {
      "code": 6007,
      "name": "stepInFuture",
      "msg": "step_ts is in the future"
    },
    {
      "code": 6008,
      "name": "zeroPrice",
      "msg": "price is zero"
    },
    {
      "code": 6009,
      "name": "publishTimeDecreased",
      "msg": "publish_time is before the last publish_time of this asset"
    },
    {
      "code": 6010,
      "name": "publishTimeInFuture",
      "msg": "publish_time is in the future"
    },
    {
      "code": 6011,
      "name": "priceTooOld",
      "msg": "publish_time is more than MAX_PRICE_AGE_SECS (120 s) before step_ts"
    },
    {
      "code": 6012,
      "name": "startNotInFuture",
      "msg": "round start must be in the future and after the last step"
    },
    {
      "code": 6013,
      "name": "roundExists",
      "msg": "a round with this start_ts is already registered on the index"
    },
    {
      "code": 6014,
      "name": "roundSlotsFull",
      "msg": "all round slots on the index are in use"
    },
    {
      "code": 6015,
      "name": "roundNotRegistered",
      "msg": "round is not registered on this index"
    },
    {
      "code": 6016,
      "name": "wrongRoundStatus",
      "msg": "round is not in the required status"
    },
    {
      "code": 6017,
      "name": "depositClosed",
      "msg": "deposits close at start_ts"
    },
    {
      "code": 6018,
      "name": "zeroAmount",
      "msg": "amount must be greater than zero"
    },
    {
      "code": 6019,
      "name": "roundNotStarted",
      "msg": "round has not reached start_ts yet"
    },
    {
      "code": 6020,
      "name": "startValueMissing",
      "msg": "no index value posted at or after start_ts yet"
    },
    {
      "code": 6021,
      "name": "endValueMissing",
      "msg": "no index value posted at or after end_ts yet"
    },
    {
      "code": 6022,
      "name": "expiryNotReached",
      "msg": "round cannot expire yet: EXPIRE_AFTER_SECS have not passed since the missing value's timestamp"
    },
    {
      "code": 6023,
      "name": "valueCaptured",
      "msg": "round value was captured: use start_round or settle_round, not expire_round"
    },
    {
      "code": 6024,
      "name": "alreadyClaimed",
      "msg": "position already claimed"
    },
    {
      "code": 6025,
      "name": "payoutExceedsDeposits",
      "msg": "claims would exceed the round's deposits"
    },
    {
      "code": 6026,
      "name": "overflow",
      "msg": "arithmetic overflow"
    },
    {
      "code": 6027,
      "name": "mathOverflow",
      "msg": "index math: overflow or result out of range"
    },
    {
      "code": 6028,
      "name": "mathZeroPrice",
      "msg": "index math: zero price"
    },
    {
      "code": 6029,
      "name": "mathDivByZero",
      "msg": "index math: division by zero"
    },
    {
      "code": 6030,
      "name": "roundDuration",
      "msg": "duration_secs must be a multiple of 60 in [MIN_ROUND_SECS, MAX_ROUND_SECS] = [300, 86400]"
    },
    {
      "code": 6031,
      "name": "universeSize",
      "msg": "universe must hold UNIVERSE_MIN..=UNIVERSE_MAX (5..=20) distinct, non-default traders"
    },
    {
      "code": 6032,
      "name": "comboRoundsActive",
      "msg": "set_universe is refused while a combo round is Open or Live"
    },
    {
      "code": 6033,
      "name": "comboMembers",
      "msg": "combo members must be 5..=10 universe slots, strictly increasing, each < universe_len"
    },
    {
      "code": 6034,
      "name": "comboDuration",
      "msg": "combo duration_secs must be a multiple of 60 in [COMBO_MIN_SECS, COMBO_MAX_SECS] = [300, 1200]"
    },
    {
      "code": 6035,
      "name": "comboStartTooFar",
      "msg": "combo start_ts is more than COMBO_MAX_LEAD_SECS (3600 s) ahead"
    },
    {
      "code": 6036,
      "name": "feedNotReached",
      "msg": "feed has not reached end_ts yet: wait for post_feed"
    },
    {
      "code": 6037,
      "name": "feedRingPassed",
      "msg": "feed ring no longer holds start_ts - 2 steps: the round cannot settle, use expire_combo_round"
    },
    {
      "code": 6038,
      "name": "comboCanSettle",
      "msg": "combo round can still settle: use settle_combo_round, not expire_combo_round"
    }
  ],
  "types": [
    {
      "name": "claimed",
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "round",
            "type": "pubkey"
          },
          {
            "name": "owner",
            "type": "pubkey"
          },
          {
            "name": "amount",
            "type": "u64"
          }
        ]
      }
    },
    {
      "name": "comboClaimed",
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "round",
            "type": "pubkey"
          },
          {
            "name": "owner",
            "type": "pubkey"
          },
          {
            "name": "amount",
            "type": "u64"
          }
        ]
      }
    },
    {
      "name": "comboDeposited",
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "round",
            "type": "pubkey"
          },
          {
            "name": "owner",
            "type": "pubkey"
          },
          {
            "name": "side",
            "type": {
              "defined": {
                "name": "side"
              }
            }
          },
          {
            "name": "amount",
            "type": "u64"
          },
          {
            "name": "offset",
            "type": "u64"
          }
        ]
      }
    },
    {
      "name": "comboExpired",
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "round",
            "type": "pubkey"
          },
          {
            "name": "expiredAt",
            "type": "i64"
          }
        ]
      }
    },
    {
      "name": "comboOpened",
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "round",
            "type": "pubkey"
          },
          {
            "name": "opener",
            "type": "pubkey"
          },
          {
            "name": "members",
            "type": "bytes"
          },
          {
            "name": "universeEpoch",
            "type": "u64"
          },
          {
            "name": "startTs",
            "type": "i64"
          },
          {
            "name": "endTs",
            "type": "i64"
          }
        ]
      }
    },
    {
      "name": "comboPosition",
      "docs": [
        "One deposit in a combo round.",
        "PDA seeds: `[\"combo_position\", round, owner, [side as u8]]` (Back = 0, Fade = 1)."
      ],
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "owner",
            "type": "pubkey"
          },
          {
            "name": "round",
            "type": "pubkey"
          },
          {
            "name": "side",
            "type": {
              "defined": {
                "name": "side"
              }
            }
          },
          {
            "name": "amount",
            "type": "u64"
          },
          {
            "name": "offset",
            "docs": [
              "Side total before this deposit (time priority for matching)."
            ],
            "type": "u64"
          },
          {
            "name": "claimed",
            "type": "bool"
          },
          {
            "name": "bump",
            "type": "u8"
          }
        ]
      }
    },
    {
      "name": "comboRound",
      "docs": [
        "One combo round: Back or Fade an equal-weight basket of 5..=10 universe traders.",
        "PDA seeds: `[\"combo\", members (members_len bytes, sorted), start_ts as i64 LE]`."
      ],
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "members",
            "docs": [
              "Universe slots, strictly increasing. Only the first `members_len` are set."
            ],
            "type": {
              "array": [
                "u8",
                10
              ]
            }
          },
          {
            "name": "membersLen",
            "type": "u8"
          },
          {
            "name": "universeEpoch",
            "docs": [
              "`Feed.universe_epoch` when the round opened (which universe the slots index)."
            ],
            "type": "u64"
          },
          {
            "name": "opener",
            "docs": [
              "Who paid the rent."
            ],
            "type": "pubkey"
          },
          {
            "name": "startTs",
            "type": "i64"
          },
          {
            "name": "endTs",
            "type": "i64"
          },
          {
            "name": "endValue",
            "docs": [
              "Replayed index value at `end_ts` (1e9 scale, starts at INDEX_ONE). Set by settle."
            ],
            "type": "u64"
          },
          {
            "name": "backTotal",
            "type": "u64"
          },
          {
            "name": "fadeTotal",
            "type": "u64"
          },
          {
            "name": "matchedTotal",
            "type": "u64"
          },
          {
            "name": "finalReturn",
            "docs": [
              "Round return at 1e9 scale. Set by `settle_combo_round`."
            ],
            "type": "i64"
          },
          {
            "name": "status",
            "type": {
              "defined": {
                "name": "roundStatus"
              }
            }
          },
          {
            "name": "refundOnly",
            "docs": [
              "True when one side was empty at start, or the round expired: full refunds."
            ],
            "type": "bool"
          },
          {
            "name": "paidOut",
            "docs": [
              "Sum of all claims paid so far. Never exceeds `back_total + fade_total`."
            ],
            "type": "u64"
          },
          {
            "name": "positions",
            "type": "u32"
          },
          {
            "name": "bump",
            "type": "u8"
          }
        ]
      }
    },
    {
      "name": "comboSettled",
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "round",
            "type": "pubkey"
          },
          {
            "name": "endValue",
            "type": "u64"
          },
          {
            "name": "finalReturn",
            "type": "i64"
          },
          {
            "name": "steps",
            "type": "u32"
          },
          {
            "name": "gapSteps",
            "type": "u32"
          },
          {
            "name": "noWeightSteps",
            "type": "u32"
          }
        ]
      }
    },
    {
      "name": "comboStarted",
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "round",
            "type": "pubkey"
          },
          {
            "name": "matchedTotal",
            "type": "u64"
          },
          {
            "name": "refundOnly",
            "type": "bool"
          }
        ]
      }
    },
    {
      "name": "config",
      "docs": [
        "Global settings. PDA seeds: `[\"config\"]`.",
        "The config PDA is the mint authority of test USDC and the owner of the vault."
      ],
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "admin",
            "type": "pubkey"
          },
          {
            "name": "keeper",
            "type": "pubkey"
          },
          {
            "name": "usdcMint",
            "type": "pubkey"
          },
          {
            "name": "vault",
            "type": "pubkey"
          },
          {
            "name": "paused",
            "type": "bool"
          },
          {
            "name": "bump",
            "type": "u8"
          }
        ]
      }
    },
    {
      "name": "deposited",
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "round",
            "type": "pubkey"
          },
          {
            "name": "owner",
            "type": "pubkey"
          },
          {
            "name": "side",
            "type": {
              "defined": {
                "name": "side"
              }
            }
          },
          {
            "name": "amount",
            "type": "u64"
          },
          {
            "name": "offset",
            "type": "u64"
          }
        ]
      }
    },
    {
      "name": "feed",
      "docs": [
        "The shared combo feed. PDA seeds: `[\"feed\"]`. Zero-copy, under the 10,240-byte",
        "limit of an account created by CPI."
      ],
      "serialization": "bytemuck",
      "repr": {
        "kind": "c"
      },
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "universe",
            "docs": [
              "Phoenix trader accounts users may pick, one per owner (keeper ranking)."
            ],
            "type": {
              "array": [
                "pubkey",
                20
              ]
            }
          },
          {
            "name": "universeLen",
            "type": "u64"
          },
          {
            "name": "universeEpoch",
            "docs": [
              "Incremented by every `set_universe`. Combo rounds record it."
            ],
            "type": "u64"
          },
          {
            "name": "lastTs",
            "docs": [
              "Timestamp of the last `post_feed`. 0 means none yet."
            ],
            "type": "i64"
          },
          {
            "name": "lastPublishTimes",
            "type": {
              "array": [
                "i64",
                3
              ]
            }
          },
          {
            "name": "activeRounds",
            "docs": [
              "Combo rounds in status Open or Live. `set_universe` needs 0."
            ],
            "type": "u64"
          },
          {
            "name": "entries",
            "docs": [
              "Ring of the last `FEED_STEPS` steps. Slot = (ts / STEP_SECS) % FEED_STEPS."
            ],
            "type": {
              "array": [
                {
                  "defined": {
                    "name": "feedEntry"
                  }
                },
                32
              ]
            }
          },
          {
            "name": "bump",
            "type": "u8"
          },
          {
            "name": "pad",
            "type": {
              "array": [
                "u8",
                7
              ]
            }
          }
        ]
      }
    },
    {
      "name": "feedEntry",
      "docs": [
        "One feed step: prices and every universe trader's weights observed at `ts`.",
        "`ts == 0` means the slot is empty."
      ],
      "serialization": "bytemuck",
      "repr": {
        "kind": "c"
      },
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "ts",
            "type": "i64"
          },
          {
            "name": "prices",
            "docs": [
              "Prices at 1e8 scale, `[SOL, BTC, ETH]`."
            ],
            "type": {
              "array": [
                "u64",
                3
              ]
            }
          },
          {
            "name": "weights",
            "docs": [
              "Weights in bps per universe slot, observed at `ts`. Slots >= `universe_len` are unused."
            ],
            "type": {
              "array": [
                {
                  "array": [
                    "i32",
                    3
                  ]
                },
                20
              ]
            }
          }
        ]
      }
    },
    {
      "name": "feedPosted",
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "stepTs",
            "type": "i64"
          }
        ]
      }
    },
    {
      "name": "indexAccount",
      "docs": [
        "One index. PDA seeds: `[\"index\", id as u64 little-endian]`. Zero-copy (about 2.6 KB)."
      ],
      "serialization": "bytemuck",
      "repr": {
        "kind": "c"
      },
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "id",
            "type": "u64"
          },
          {
            "name": "members",
            "docs": [
              "Trader pubkeys (informational). Only the first `members_len` are set."
            ],
            "type": {
              "array": [
                "pubkey",
                10
              ]
            }
          },
          {
            "name": "membersLen",
            "type": "u64"
          },
          {
            "name": "value",
            "docs": [
              "Current index value at 1e9 scale."
            ],
            "type": "u64"
          },
          {
            "name": "lastStepTs",
            "docs": [
              "Timestamp of the last posted step. 0 means no step yet."
            ],
            "type": "i64"
          },
          {
            "name": "lastPrices",
            "docs": [
              "Last prices at 1e8 scale, order `[SOL, BTC, ETH]`."
            ],
            "type": {
              "array": [
                "u64",
                3
              ]
            }
          },
          {
            "name": "lastPublishTimes",
            "type": {
              "array": [
                "i64",
                3
              ]
            }
          },
          {
            "name": "lastApplied",
            "docs": [
              "Weights applied in the last step (after lag and limit), for clients."
            ],
            "type": {
              "array": [
                "i32",
                3
              ]
            }
          },
          {
            "name": "pad0",
            "type": "i32"
          },
          {
            "name": "weightRing",
            "docs": [
              "Ring of observed weights. Slot = (ts / STEP_SECS) % WEIGHT_RING."
            ],
            "type": {
              "array": [
                {
                  "defined": {
                    "name": "weightSlot"
                  }
                },
                3
              ]
            }
          },
          {
            "name": "valueRing",
            "docs": [
              "Ring of the last `VALUE_RING` (ts, value) pairs. `value_head` is the next write slot."
            ],
            "type": {
              "array": [
                {
                  "defined": {
                    "name": "valuePoint"
                  }
                },
                64
              ]
            }
          },
          {
            "name": "valueHead",
            "type": "u64"
          },
          {
            "name": "valueLen",
            "type": "u64"
          },
          {
            "name": "rounds",
            "type": {
              "array": [
                {
                  "defined": {
                    "name": "roundSlot"
                  }
                },
                32
              ]
            }
          },
          {
            "name": "bump",
            "type": "u8"
          },
          {
            "name": "pad1",
            "type": {
              "array": [
                "u8",
                7
              ]
            }
          }
        ]
      }
    },
    {
      "name": "position",
      "docs": [
        "One deposit. PDA seeds: `[\"position\", round, owner, [side as u8]]`",
        "(Back = 0, Fade = 1). So each wallet has at most one position per side per round."
      ],
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "owner",
            "type": "pubkey"
          },
          {
            "name": "round",
            "type": "pubkey"
          },
          {
            "name": "side",
            "type": {
              "defined": {
                "name": "side"
              }
            }
          },
          {
            "name": "amount",
            "type": "u64"
          },
          {
            "name": "offset",
            "docs": [
              "Side total before this deposit (time priority for matching)."
            ],
            "type": "u64"
          },
          {
            "name": "claimed",
            "type": "bool"
          },
          {
            "name": "bump",
            "type": "u8"
          }
        ]
      }
    },
    {
      "name": "round",
      "docs": [
        "One 24-hour round on one index.",
        "PDA seeds: `[\"round\", index, start_ts as i64 little-endian]`."
      ],
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "index",
            "type": "pubkey"
          },
          {
            "name": "startTs",
            "type": "i64"
          },
          {
            "name": "endTs",
            "type": "i64"
          },
          {
            "name": "startValue",
            "type": "u64"
          },
          {
            "name": "endValue",
            "type": "u64"
          },
          {
            "name": "backTotal",
            "type": "u64"
          },
          {
            "name": "fadeTotal",
            "type": "u64"
          },
          {
            "name": "matchedTotal",
            "type": "u64"
          },
          {
            "name": "finalReturn",
            "docs": [
              "Round return at 1e9 scale. Set by `settle_round`."
            ],
            "type": "i64"
          },
          {
            "name": "status",
            "type": {
              "defined": {
                "name": "roundStatus"
              }
            }
          },
          {
            "name": "refundOnly",
            "docs": [
              "True when one side was empty at start: every position gets its full refund."
            ],
            "type": "bool"
          },
          {
            "name": "paidOut",
            "docs": [
              "Sum of all claims paid so far. Never exceeds `back_total + fade_total`."
            ],
            "type": "u64"
          },
          {
            "name": "positions",
            "type": "u32"
          },
          {
            "name": "bump",
            "type": "u8"
          }
        ]
      }
    },
    {
      "name": "roundExpired",
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "round",
            "type": "pubkey"
          },
          {
            "name": "expiredAt",
            "type": "i64"
          }
        ]
      }
    },
    {
      "name": "roundOpened",
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "index",
            "type": "pubkey"
          },
          {
            "name": "round",
            "type": "pubkey"
          },
          {
            "name": "startTs",
            "type": "i64"
          },
          {
            "name": "endTs",
            "type": "i64"
          }
        ]
      }
    },
    {
      "name": "roundSettled",
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "round",
            "type": "pubkey"
          },
          {
            "name": "endValue",
            "type": "u64"
          },
          {
            "name": "finalReturn",
            "type": "i64"
          }
        ]
      }
    },
    {
      "name": "roundSlot",
      "docs": [
        "A round registered on the index. The program captures the round's start and end",
        "values in `post_step`, so start/settle never depend on how quickly they are called."
      ],
      "serialization": "bytemuck",
      "repr": {
        "kind": "c"
      },
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "startTs",
            "type": "i64"
          },
          {
            "name": "endTs",
            "type": "i64"
          },
          {
            "name": "startValue",
            "type": "u64"
          },
          {
            "name": "endValue",
            "type": "u64"
          },
          {
            "name": "used",
            "type": "u8"
          },
          {
            "name": "hasStart",
            "type": "u8"
          },
          {
            "name": "hasEnd",
            "type": "u8"
          },
          {
            "name": "pad",
            "type": {
              "array": [
                "u8",
                5
              ]
            }
          }
        ]
      }
    },
    {
      "name": "roundStarted",
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "round",
            "type": "pubkey"
          },
          {
            "name": "startValue",
            "type": "u64"
          },
          {
            "name": "matchedTotal",
            "type": "u64"
          },
          {
            "name": "refundOnly",
            "type": "bool"
          }
        ]
      }
    },
    {
      "name": "roundStatus",
      "type": {
        "kind": "enum",
        "variants": [
          {
            "name": "open"
          },
          {
            "name": "live"
          },
          {
            "name": "settled"
          }
        ]
      }
    },
    {
      "name": "side",
      "type": {
        "kind": "enum",
        "variants": [
          {
            "name": "back"
          },
          {
            "name": "fade"
          }
        ]
      }
    },
    {
      "name": "stepPosted",
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "index",
            "type": "pubkey"
          },
          {
            "name": "stepTs",
            "type": "i64"
          },
          {
            "name": "contiguous",
            "type": "bool"
          },
          {
            "name": "applied",
            "type": {
              "array": [
                "i32",
                3
              ]
            }
          },
          {
            "name": "limitBps",
            "type": "u32"
          },
          {
            "name": "rho",
            "type": {
              "array": [
                "i64",
                3
              ]
            }
          },
          {
            "name": "value",
            "type": "u64"
          }
        ]
      }
    },
    {
      "name": "universeSet",
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "universeLen",
            "type": "u64"
          },
          {
            "name": "universeEpoch",
            "type": "u64"
          }
        ]
      }
    },
    {
      "name": "valuePoint",
      "docs": [
        "One index value at a step."
      ],
      "serialization": "bytemuck",
      "repr": {
        "kind": "c"
      },
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "ts",
            "type": "i64"
          },
          {
            "name": "value",
            "type": "u64"
          }
        ]
      }
    },
    {
      "name": "weightSlot",
      "docs": [
        "Weights observed at `ts`. `ts == 0` means the slot is empty."
      ],
      "serialization": "bytemuck",
      "repr": {
        "kind": "c"
      },
      "type": {
        "kind": "struct",
        "fields": [
          {
            "name": "ts",
            "type": "i64"
          },
          {
            "name": "w",
            "type": {
              "array": [
                "i32",
                3
              ]
            }
          },
          {
            "name": "pad",
            "type": "i32"
          }
        ]
      }
    }
  ]
};
