---
slug: loops
title: Loops
description: Second fixture lesson of the elective track.
minutes: 20
---
Fixture.

## Exercises

Program exercises: the server compiles them with the test file and runs each test.

```exercise
id: rust-add
title: "Fix it: add two numbers"
prompt: |
  `add` subtracts. Make it add, without `wrapping_add`.
languages: [rust]
starter:
  rust: |
    pub fn add(a: i32, b: i32) -> i32 {
        a - b
    }
test_file:
  rust: |
    use exercise::*;

    #[test]
    fn adds_small_numbers() {
        assert_eq!(add(1, 2), 3);
    }

    #[tokio::test]
    async fn adds_negatives() {
        assert_eq!(add(-4, 1), -3);
    }
lints: [clippy::unwrap_used]
forbid:
  - pattern: '\.wrapping_add\('
    message: "Use the `+` operator: this exercise is about plain addition."
hints: ["Use +."]
time_limit_ms: 2000
```

```exercise
id: go-add
title: "Fix it: add two numbers in Go"
prompt: |
  `Add` subtracts. Make it add.
languages: [go]
starter:
  go: |
    package exercise

    func Add(a, b int) int {
    	return a - b
    }
test_file:
  go: |
    package exercise

    import "testing"

    func TestAddsSmallNumbers(t *testing.T) {
    	t.Logf("Add(1, 2)")
    	if got := Add(1, 2); got != 3 {
    		t.Errorf("Add(1, 2) = %d, want 3", got)
    	}
    }

    func TestAddsNegatives(t *testing.T) {
    	if got := Add(-4, 1); got != -3 {
    		t.Errorf("Add(-4, 1) = %d, want -3", got)
    	}
    }
```
