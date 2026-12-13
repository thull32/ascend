---
slug: json-and-apis
title: "JSON and APIs: strict decoding, honest types and one place for errors"
description: Why encoding/json is strict about types and silent about almost everything else, how to decode a request body properly, absent versus null versus zero in a PATCH, numbers, times and names, what encoding does to nil slices and HTML, what encoding/json/v2 changes in Go 1.27, validating by parsing into domain types, and one function that turns every error into a response.
minutes: 50
difficulty: medium
tags: [go, golang, json, encoding-json, json-v2, validation, error-responses, problem-details, api-design, services]
---
In a FastAPI service, the request body is a pydantic model, and most of this lesson happens without you:

```python
class UpdateUser(BaseModel):
    name: str | None = None
    email: EmailStr | None = None
    age: int | None = Field(default=None, ge=13)

@app.patch("/users/{user_id}")
def update(user_id: int, body: UpdateUser):
    user = repo.get(user_id)
    user.update(body.model_dump(exclude_unset=True))
    return user
```

Pydantic parses, coerces, validates, answers 422 with a list of field errors, and `exclude_unset=True` tells you which fields the client actually sent. The first Go port keeps the shape and loses all of that:

```go
type UpdateUser struct {
	Name  string `json:"name"`
	Email string `json:"email"`
	Age   int    `json:"age"`
}

func updateUser(store *Store) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		var req UpdateUser
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)
			return
		}
		id := r.PathValue("id")
		u := store.Get(id)
		u.Name, u.Email, u.Age = req.Name, req.Email, req.Age
		store.Put(id, u)
		json.NewEncoder(w).Encode(u)
	}
}
```

User 7 starts as `{"name":"Ada","email":"ada@example.com","age":36}`. Five PATCH bodies, each against a fresh copy (Go 1.27.1):

```text
{"age": 37}                          -> 200 {"name":"","email":"","age":37}
{"agee": 37}                         -> 200 {"name":"","email":"","age":0}
{"NAME": "Ada", "nAmE": "Mallory"}   -> 200 {"name":"Mallory","email":"","age":0}
{"age": 37}{"name": "ignored"}       -> 200 {"name":"","email":"","age":37}
{"age": "37"}                        -> 400 json: cannot unmarshal string into Go struct field UpdateUser.age of type int
```

1. **Changing the age erased the name and email.** An absent member leaves the Go field at its zero value, and the handler cannot tell "not sent" from "sent as empty".
2. **A typo wiped the user.** `agee` matched nothing, `encoding/json` ignores unknown members by default, and the request succeeded.
3. **`NAME` and `nAmE` both matched `name`.** Decoding into a struct matches member names case-insensitively, and the last one wins.
4. **The body held two JSON values and the server read one.** `Decoder.Decode` reads the next value from a stream and stops; whatever follows is never looked at.
5. **The 400 shows the client a Go type name.** The decoder's error was written for a Go programmer, and it is now part of your API.

`encoding/json` is strict about types (a string is never coerced into an `int`, unlike pydantic's default) and silent about almost everything else: absent members, unknown members, duplicate members, case, trailing data. This lesson makes the silent parts loud, then builds the error boundary every handler shares. It continues from [net/http done right](/learn/go/services-in-go/net-http-done-right), whose error-returning handler adapter is where that boundary plugs in.

## Decoding a body: one object, known fields, bounded size

Each of the habit's decoding problems has a specific fix, and they belong together in one function:

```go
// decodeJSON decodes exactly one JSON object from r's body into dst.
func decodeJSON(w http.ResponseWriter, r *http.Request, dst any) error {
	if ct := r.Header.Get("Content-Type"); ct != "" {
		mt, _, err := mime.ParseMediaType(ct)
		if err != nil || mt != "application/json" {
			return &BadRequest{http.StatusUnsupportedMediaType, "Content-Type must be application/json"}
		}
	}
	dec := json.NewDecoder(http.MaxBytesReader(w, r.Body, maxBodyBytes))
	dec.DisallowUnknownFields()
	if err := dec.Decode(dst); err != nil {
		return decodeError(err)
	}
	if err := dec.Decode(&struct{}{}); err != io.EOF {
		return &BadRequest{http.StatusBadRequest, "body must contain a single JSON object"}
	}
	return nil
}
```

- **`http.MaxBytesReader`** stops reading after `maxBodyBytes` (1 MiB here) with a `*http.MaxBytesError`, so a client cannot make the server buffer a gigabyte of JSON. The net/http lesson set a server-wide limit with `MaxBytesHandler`; a per-route limit belongs here, where you know what the body should be.
- **`DisallowUnknownFields`** turns the typo into an error.
- **The second `Decode` must return `io.EOF`.** That is the only way to know the body held exactly one value. `json.Unmarshal` checks this for you (it reports "invalid character '{' after top-level value"), but the `Decoder` is built for streams of values, so checking is your job. `dec.More()` is the other common spelling, but it reports nothing more after a stray `}` or `]` (measured: `{"a":1} }` gives `false`), so the second `Decode` is the stricter check.
- **The `Content-Type` check** answers a form post or a text body with 415 instead of a confusing parse error. This version accepts a missing header, which is lenient; a public API can require it.

Should you use `Decoder` at all, or read the body with `io.ReadAll` and call `json.Unmarshal`? `Unmarshal` checks trailing data for free and reports syntax errors against a complete buffer; `Decoder` reads from the stream without a second copy and needs the `io.EOF` check. Both are fine behind `MaxBytesReader`; never use `io.ReadAll` without it.

### Errors a client can act on

The decoder returns a handful of error types, and each deserves its own message:

```go
func decodeError(err error) error {
	var syntaxErr *json.SyntaxError
	var typeErr *json.UnmarshalTypeError
	var tooBig *http.MaxBytesError
	switch {
	case errors.As(err, &syntaxErr):
		return &BadRequest{http.StatusBadRequest, fmt.Sprintf("malformed JSON at byte %d", syntaxErr.Offset)}
	case errors.Is(err, io.ErrUnexpectedEOF):
		return &BadRequest{http.StatusBadRequest, "malformed JSON: body ends early"}
	case errors.As(err, &typeErr) && typeErr.Field != "":
		return &BadRequest{http.StatusBadRequest, fmt.Sprintf("field %q must be a JSON %s", typeErr.Field, jsonKind(typeErr.Type.String()))}
	case errors.As(err, &typeErr):
		return &BadRequest{http.StatusBadRequest, "body must be a JSON object"}
	case errors.Is(err, io.EOF):
		return &BadRequest{http.StatusBadRequest, "body must not be empty"}
	case errors.As(err, &tooBig):
		return &BadRequest{http.StatusRequestEntityTooLarge, fmt.Sprintf("body must not be larger than %d bytes", tooBig.Limit)}
	case strings.HasPrefix(err.Error(), "json: unknown field "):
		// encoding/json (v1) has no error type for this one.
		return &BadRequest{http.StatusBadRequest, "unknown field " + strings.TrimPrefix(err.Error(), "json: unknown field ")}
	default:
		return err // not the client's fault: a 500
	}
}
```

```text
valid             -> 200 created {Name:Ada Email: Age:36}
trailing value    -> 400 body must contain a single JSON object
trailing garbage  -> 400 body must contain a single JSON object
unknown field     -> 400 unknown field "admin"
wrong type        -> 400 field "age" must be a JSON number
not an object     -> 400 body must be a JSON object
syntax error      -> 400 malformed JSON at byte 16
truncated         -> 400 malformed JSON: body ends early
empty             -> 400 body must not be empty
too large         -> 413 body must not be larger than 1048576 bytes
form post         -> 415 Content-Type must be application/json
```

Two details are worth knowing. A truncated body is not a `*json.SyntaxError`: the decoder returns `io.ErrUnexpectedEOF`, and an empty body returns plain `io.EOF`, so a handler that only checks for `SyntaxError` answers both with a 500. And the unknown-field error in v1 is an unexported string error, so the only way to recognise it is its text, the kind of matching the errors lesson warns against. v2 fixes that with a sentinel, below. Every message here is one you wrote, with values the client sent; none contains a Go type name.

## Absent, null and zero

A plain field cannot tell three different requests apart:

```text
{}
  plain:    {Nickname: Age:0}
  pointer:  nickname=nil age=nil
  optional: nickname=absent age=absent
{"age": 0}
  plain:    {Nickname: Age:0}
  pointer:  nickname=nil age=0
  optional: nickname=absent age=0
{"nickname": null}
  plain:    {Nickname: Age:0}
  pointer:  nickname=nil age=nil
  optional: nickname=null age=absent
{"nickname": "", "age": 37}
  plain:    {Nickname: Age:37}
  pointer:  nickname= age=37
  optional: nickname= age=37
```

The mechanism is the zero-value rule from [zero values and composite types](/learn/go/the-go-way/zero-values-and-composite-types): `Unmarshal` only writes fields whose members are present, and every field starts at its zero value. So `{}` and `{"age": 0}` produce the same struct. A pointer field adds one bit: `nil` means "not sent", and a non-nil pointer to `0` means "set to zero". It cannot tell `null` from absent, because a JSON `null` decodes into a pointer as `nil`. For most PATCH endpoints that is enough. When the API needs a third state, "clear this field", the type has to record presence itself:

```go
// Optional records whether a JSON member was present, and whether it was null.
type Optional[T any] struct {
	Set   bool // the member was in the body
	Null  bool // its value was null
	Value T
}

// UnmarshalJSON is only called when the member is present, which is what
// lets Set tell an absent member from one sent as null.
func (o *Optional[T]) UnmarshalJSON(b []byte) error {
	o.Set = true
	if string(b) == "null" {
		o.Null = true
		return nil
	}
	return json.Unmarshal(b, &o.Value)
}
```

| Shape | Tells apart | Use it for | Costs |
|---|---|---|---|
| Plain fields | Nothing | Create requests, where every field is required or has a real default | Silent data loss if reused for updates |
| Pointer fields | Absent from set | Most PATCH bodies | `nil` checks, and `null` means "unchanged" |
| `Optional[T]` | Absent, null, set | PATCH where `null` means "clear" (JSON Merge Patch, RFC 7396, works this way) | A custom type and its tests |
| Separate request structs per operation | Whatever each operation needs | Always: `CreateUser` and `UpdateUser` are different contracts | More types, which is the point |

The last row is the one reviewers ask for first. A single `User` struct used for create, update and response is the root of most of these bugs: the create needs required fields, the update needs presence, and the response must never contain the password hash. Three operations, three types, each a few lines.

## Numbers, times and names

**Numbers.** JSON has one number type. Decoding into a concrete Go type is exact, but decoding into `any` produces `float64`, which has 53 bits of mantissa:

```text
into any:       float64 9007199254740992
with UseNumber: json.Number 9007199254740993
into int64:     9007199254740993
encoded:        {"id":9007199254740993} and {"id":"9007199254740993"}
```

The id changed by one, silently. `Decoder.UseNumber` keeps the literal as a `json.Number` string, which is the fix when you must decode into `any` (a proxy, a webhook relay). Your Go code is exact with an `int64` field, but your API's clients may not be: JavaScript's numbers are float64 too, so a browser reading `9007199254740993` gets `...992`. The usual answer is to send 64-bit ids as strings, either with a `string` type or the `,string` tag option shown in the last line. Decide this at design time; changing an id from number to string later breaks every typed client.

**Times.** `time.Time` encodes as RFC 3339 (`"2026-12-13T09:30:00Z"`) and decodes only from RFC 3339, so `"2026-12-13"` is an error. Durations are the trap: v1 encodes `time.Duration` as integer nanoseconds (`1500000000` for 1.5 s), which no client expects, and v2 refuses to encode it at all without an explicit choice. Put the unit in the name (`timeout_ms` as an integer) or use a string your code parses.

**Names.** Without a tag, the Go field name is the JSON name. With one, the tag wins, `json:"-"` excludes a field entirely (the password hash), and the `omitempty` and `omitzero` options decide what is left out (below). The surprise is on decode: v1 matches member names to fields case-insensitively, so `NAME`, `Name` and `nAmE` all land in `name`, and when several are present the last one wins. That is how the opening's request became Mallory. It matters for more than tidiness: the v2 package's "Security Considerations" documentation describes two services that parse the same JSON differently (one case-sensitively, one not) as a way to get a request authorised as one user and executed as another. Embedded structs promote their fields into the parent object, with Go's own shadowing rules when names collide.

## Encoding: what the client actually receives

One struct, encoded by v1 with the values responses most often hold:

```text
{
  "tags": null,
  "roles": [],
  "quota": {
    "api": 1000,
    "seats": 5,
    "storage": 10
  },
  "bio": "<script>alert(1)</script> & co",
  "status": "active",
  "created": "2026-12-13T09:30:00Z",
  "deleted": "0001-01-01T00:00:00Z",
  "timeout": 1500000000,
  "by_status": {
    "active": 40,
    "suspended": 2
  }
}
```

- **`null` against `[]`.** `Tags` was a nil slice (nothing appended), `Roles` an empty one. To a Go programmer they are nearly the same; to a TypeScript client, `account.tags.length` throws on one of them. The zero-values lesson's nil-versus-empty distinction becomes an API contract here: a list field should always be an array. Initialise it (`make([]string, 0)`) at the place the response is built, or use v2, which encodes nil slices as `[]`.
- **Map keys are sorted** by v1, so output is deterministic and diffable. v2 does not sort unless you ask for `json.Deterministic(true)`.
- **HTML is escaped.** v1 escapes `<`, `>` and `&` so that JSON pasted into a `<script>` tag cannot close it. Harmless for an API client, surprising in logs and signatures; `Encoder.SetEscapeHTML(false)` turns it off, and v2 does not escape by default.
- **`omitempty` did not omit the zero time.** `omitempty` omits false, 0, nil and empty strings, slices and maps; a `time.Time` is a struct, never "empty". Go 1.24 added `omitzero`, which omits a value that is its type's zero value, or for which an `IsZero() bool` method returns true: `suspended`, tagged `omitzero`, is absent above.
- **`status` is a string** because `Status`, an `int` enumeration built with `iota`, implements `encoding.TextMarshaler`. The same method makes it a string map key (`by_status`), and the matching `UnmarshalText` rejects `"deleted"` at decode time with `invalid status "deleted"`. This is the [designing types](/learn/go/errors-and-types/designing-types) lesson's enum at the API edge: clients see stable names, the code keeps the type, and an unknown value cannot get in. Prefer `MarshalText` over `MarshalJSON` for anything that is a string: it is simpler, and it covers map keys and other encodings too.

The enum's two methods:

```go
// MarshalText makes Status a string in JSON, in map keys too.
func (s Status) MarshalText() ([]byte, error) {
	name, ok := statusNames[s]
	if !ok {
		return nil, fmt.Errorf("invalid status %d", int(s))
	}
	return []byte(name), nil
}

// UnmarshalText accepts only the names MarshalText produces.
func (s *Status) UnmarshalText(b []byte) error {
	for k, v := range statusNames {
		if v == string(b) {
			*s = k
			return nil
		}
	}
	return fmt.Errorf("invalid status %q", b)
}
```

## `encoding/json/v2` in Go 1.27

Go 1.27 shipped `encoding/json/v2` and `encoding/json/jsontext` as standard packages, after a period as a `GOEXPERIMENT`. The release notes say two things a reader on 1.27 needs. First, the existing `encoding/json` "is now backed by the v2 implementation": its behaviour is preserved, but "the exact text of error messages may differ", so code that matches on error strings (the unknown-field case above) should be re-tested. `GOEXPERIMENT=nojsonv2` restores the old implementation, and the notes say that opt-out is expected to be removed. Second, v2 "chooses stricter, more interoperable defaults". The v1 package documentation now lists every difference and says new usages "are encouraged to use encoding/json/v2 instead". The opening's bodies through v2, with `RejectUnknownMembers(true)`:

```text
{"agee": 37}                         -> {Name: Email: Age:0} err=json: cannot unmarshal JSON string into Go main.UpdateUser: unknown object member name "agee"
    errors.Is(err, json.ErrUnknownName): true
{"NAME": "Ada", "nAmE": "Mallory"}   -> {Name: Email: Age:0} err=json: cannot unmarshal JSON string into Go main.UpdateUser: unknown object member name "NAME"
    errors.Is(err, json.ErrUnknownName): true
{"name": "Ada", "name": "Mallory"}   -> {Name:Ada Email: Age:0} err=jsontext: duplicate object member name "name"
{"age": 37}{"name": "ignored"}       -> {Name: Email: Age:37} err=jsontext: invalid character '{' after top-level value after offset 11
{"age": "37"}                        -> {Name: Email: Age:0} err=json: cannot unmarshal JSON string into Go int within "/age"
marshal: {"tags":[],"bio":"<b>&</b>","timeout" err=json: cannot marshal from Go time.Duration within "/timeout": no default representation
```

| Behaviour | `encoding/json` (v1) | `encoding/json/v2` |
|---|---|---|
| Member name matching | Case-insensitive | Case-sensitive (`MatchCaseInsensitiveNames` or the `case:ignore` tag option to opt in) |
| Duplicate members | Last one wins | Error |
| Unknown members | Ignored; `DisallowUnknownFields` gives a string error | Ignored; `RejectUnknownMembers(true)` gives an error matching `json.ErrUnknownName` |
| Trailing data | `Unmarshal` rejects it; `Decoder` leaves it | `Unmarshal` and `UnmarshalRead` reject it |
| Invalid UTF-8 | Replaced with U+FFFD | Error |
| Nil slice and map | `null` | `[]` and `{}` |
| `omitempty` | Go's notion of empty (0, false, nil, "") | JSON's: omits what would encode as `null`, `""`, `{}` or `[]`; use `omitzero` for Go zero values |
| `time.Duration` | Integer nanoseconds | Error unless you choose a format |
| HTML characters, map order | Escaped; sorted | Not escaped; not sorted |
| Error location | Go struct field name | A JSON Pointer (`/age`) into the input |

Notice the last row of the output: when decoding fails, the struct may already hold some of the input (`Age:37` before the trailing value was found). Never use a value whose decode returned an error.

This course's position: on Go 1.27, decode requests with v2 in new code (`json.UnmarshalRead(r.Body, &req, json.RejectUnknownMembers(true))` behind `MaxBytesReader`), because its defaults close the case, duplicate and trailing-data holes without a hand-written decoder. Switching the encoding of an existing API is a contract change (nil slices, `omitempty`, durations, HTML escaping), so do it deliberately, with response snapshots before and after, or keep v1 for encoding until you can. The rest of this lesson shows v1 because most code you will review is v1.

## Validate by parsing into a type that cannot be wrong

Decoding proves the body has the right shape. Whether the email is an email and the age is plausible is validation, and pydantic did it inside the model. Go teams do it in one of two ways.

**Struct tags with a validator.** `go-playground/validator` is the common choice, and gin builds request binding on it:

```go
type CreateUser struct {
	Name  string `json:"name" validate:"required,max=100"`
	Email string `json:"email" validate:"required,email"`
	Age   int    `json:"age" validate:"gte=13,lte=150"`
}

// One validator for the process: it caches what it learns about each type.
var validate = validator.New(validator.WithRequiredStructEnabled())
```

```text
Key: 'CreateUser.Name' Error:Field validation for 'Name' failed on the 'required' tag
Key: 'CreateUser.Email' Error:Field validation for 'Email' failed on the 'email' tag
Key: 'CreateUser.Age' Error:Field validation for 'Age' failed on the 'gte' tag
field=Name tag=required param=""
field=Email tag=email param=""
field=Age tag=gte param="13"
```

It is concise and declarative, which is why it is popular. A reviewer weighs four things against it. The rules are strings the compiler never checks (`gte=13` typed as `gt=13` compiles). The errors name Go fields (`Name`, `CreateUser.Name`), so you need `RegisterTagNameFunc` and a translation layer before a client sees them. Rules that need a database or business context do not fit in a tag at all, and cross-field tags (`eqfield`, `gtfield`) read poorly once there are more than one or two. And the output is still a plain `CreateUser` that the rest of the code must trust was validated.

**Parse, don't validate.** Alexis King's ["Parse, don't validate"](https://lexi-lambda.github.io/blog/2019/11/05/parse-don-t-validate/) (2019) gives the rule its name: a validator checks and throws the knowledge away; a parser returns a more precise type that keeps it. In Go, decode into a transport struct, then convert it with a constructor into a domain type that cannot be built invalid:

```go
// User can only be built by NewUser, so every User is valid.
type User struct {
	name  string
	email string
	age   int
}

// NewUser parses raw input into a User, or reports every problem at once.
func NewUser(name, email string, age int) (User, error) {
	fields := map[string]string{}
	name = strings.TrimSpace(name)
	if name == "" || len(name) > 100 {
		fields["name"] = "must be 1 to 100 characters"
	}
	addr, err := mail.ParseAddress(email)
	if err != nil || addr.Name != "" {
		fields["email"] = "must be an email address"
	}
	if age < 13 || age > 150 {
		fields["age"] = "must be between 13 and 150"
	}
	if len(fields) > 0 {
		return User{}, &ValidationError{Fields: fields}
	}
	return User{name: name, email: strings.ToLower(addr.Address), age: age}, nil
}
```

Unexported fields mean no other package can write `User{age: 7}`; every function that takes a `User` gets a valid one, and the check runs exactly once, at the boundary. The errors are keyed by JSON names because you wrote them. It is the same idea as the Rust track's [make illegal states unrepresentable](/learn/rust/errors-and-types/make-illegal-states-unrepresentable), with a constructor where Rust uses `TryFrom`. This course recommends the constructor for domain rules, and accepts tags for shallow shape checks (required, length) on large request structs, provided their errors are translated to JSON names before they leave.

## One place where errors become responses

Every handler now produces errors of several kinds: a bad body, a validation failure, a domain error such as "not found", an overload, and failures that are nobody's fault but yours. The [net/http lesson's](/learn/go/services-in-go/net-http-done-right) `apiFunc` adapter routes every one of them to a single function:

```go
// writeError is the only place an error becomes a response.
func writeError(w http.ResponseWriter, r *http.Request, err error) {
	var p Problem
	var bad *BadRequest
	var invalid *ValidationError
	var busy *BusyError
	switch {
	case errors.As(err, &bad):
		p.Status, p.Code, p.Detail = bad.Status, "bad_request", bad.Msg
	case errors.As(err, &invalid):
		p.Status, p.Code, p.Errors = http.StatusUnprocessableEntity, "invalid", invalid.Fields
	case errors.Is(err, ErrNotFound):
		p.Status, p.Code = http.StatusNotFound, "not_found"
	case errors.Is(err, ErrEmailTaken):
		p.Status, p.Code, p.Detail = http.StatusConflict, "email_taken", "that email is already registered"
	case errors.As(err, &busy):
		p.Status, p.Code = http.StatusServiceUnavailable, "busy"
		w.Header().Set("Retry-After", strconv.Itoa(max(1, int(busy.RetryAfter.Seconds()))))
	default:
		// Ours to fix: log the whole chain once, send a fixed message.
		p.Status, p.Code = http.StatusInternalServerError, "internal"
		slog.ErrorContext(r.Context(), "request failed",
			"id", r.Header.Get("X-Request-Id"), "method", r.Method, "path", r.URL.Path, "err", err)
	}
	p.Type = "https://api.example.com/problems/" + p.Code
	p.Title = http.StatusText(p.Status)
	writeJSON(w, p.Status, "application/problem+json", p)
}
```

```text
201 application/json
  {"name":"Ada","email":"ada@example.com"}
400 application/problem+json
  {"type":"https://api.example.com/problems/bad_request","title":"Bad Request","status":400,"detail":"body must be one JSON object with the documented fields","code":"bad_request"}
422 application/problem+json
  {"type":"https://api.example.com/problems/invalid","title":"Unprocessable Entity","status":422,"code":"invalid","errors":{"age":"must be between 13 and 150","email":"must be an email address","name":"must be 1 to 100 characters"}}
409 application/problem+json
  {"type":"https://api.example.com/problems/email_taken","title":"Conflict","status":409,"detail":"that email is already registered","code":"email_taken"}
503 application/problem+json Retry-After: 2
  {"type":"https://api.example.com/problems/busy","title":"Service Unavailable","status":503,"code":"busy"}
level=ERROR msg="request failed" id=req-7 method=POST path=/users err="creating user: insert user: dial tcp 10.0.4.7:5432: connect: connection refused"
500 application/problem+json
  {"type":"https://api.example.com/problems/internal","title":"Internal Server Error","status":500,"code":"internal"}
```

The decisions it encodes:

- **`errors.Is` and `errors.As`, not `==`.** The store wrapped its error twice (`creating user: insert user: …`), and the mapping still finds what it is looking for anywhere in the chain. That is the wrapping contract from [errors are values](/learn/go/errors-and-types/errors-are-values): wrap with `%w` on the way up, match once at the edge.
- **A stable code and a human message.** Clients branch on `code` (or on `type`, the RFC's identifier), which you promise never to rename; `detail` you may reword. Every string in a body is one you wrote.
- **Logged once, only when it is yours.** 5xx responses are logged with the whole chain and the request id; the client gets a fixed message. 4xx responses are the client's business: count them in metrics, do not log each at ERROR. The [observability lesson](/learn/go/services-in-go/configuration-logging-and-observability) builds the logger and the metrics properly.
- **The body is RFC 9457 problem details**, `application/problem+json` with `type`, `title`, `status` and `detail`, plus two extension members, `code` and `errors`. The RFC (which obsoletes RFC 7807) says clients must ignore extension members they do not recognise, so adding fields is safe, and its security section asks you not to expose implementation details such as a stack dump.
- **Encode first, then write.** `writeJSON` marshals into a buffer before setting headers, so an encoding failure becomes a clean 500, not a 200 with half a body.

| Status | When | Note |
|---|---|---|
| 400 | The request cannot be parsed: malformed JSON, wrong types, unknown fields | Message names the field or byte offset |
| 422 | Parsed fine, but the values break a rule | RFC 9110, 15.5.21; field errors keyed by JSON name |
| 404 | The resource does not exist, or the caller may not know it exists | RFC 9110, 15.5.4: a server MAY answer 404 to hide a forbidden resource |
| 409 | Conflicts with current state: duplicate email, already shipped | RFC 9110, 15.5.10: the client might resolve it and resubmit |
| 413 | Body over the limit | From `*http.MaxBytesError` |
| 415 | Wrong `Content-Type` | Checked before decoding |
| 429 | This client is over its rate limit | `Retry-After` if you know when |
| 503 | Overloaded or a dependency is down, temporarily | `Retry-After`; never for a bug |
| 500 | Everything else: ours to fix | Fixed body, one log line |

Some teams answer every client error with 400 and put the detail in the code; that is defensible if it is consistent. What is not defensible is two handlers answering the same failure with different statuses, which is what per-handler mapping produces.

### The same boundary in Rust

The Rust track's [errors at the boundary](/learn/rust/errors-and-types/errors-at-the-boundary) builds this boundary in axum, and the ideas are identical: domain errors that know nothing about HTTP, one mapping to status and code, a fixed message for 5xx, one log line with the chain, retryability on the error. The mechanisms differ in what the compiler checks:

| | Go | Rust (axum) |
|---|---|---|
| Where the mapping lives | A function you call, `writeError`, reached through an adapter you chose to use | `impl IntoResponse for ApiError`, required by the handler's return type |
| A handler that forgets it | Compiles: it can write its own ad hoc error | Cannot happen: every `Err` goes through `IntoResponse` |
| A new error kind | Falls into `default` and becomes a 500 silently | A `match` with no wildcard arm fails to compile until someone picks a status |
| Matching | `errors.Is` and `errors.As` walk a wrapped chain at run time | `match` on enum variants, checked statically; `?` converts with `From` |

In Go, the boundary is a convention, and conventions need enforcement: one adapter type for every route, a linter or a review rule against `http.Error` in handlers, and a test per domain error. The second exercise is that refactoring.

## What it costs

One `CreateOrder` request (203 bytes: an id, two line items, a null, a string and two tags) and its response, benchmarked on this track's machine (Go 1.27.1, a 32-thread Ryzen 9 9950X3D under WSL2, shared and busy), median of six runs:

| Operation | Time | Allocations | Bytes |
|---|---|---|---|
| v1 `Unmarshal` | 0.95 µs | 7 | 256 |
| v1 `Decoder` with `DisallowUnknownFields` and the EOF check | 1.7 µs | 15 | 1,244 |
| v2 `UnmarshalRead` with `RejectUnknownMembers` | 0.91 µs | 8 | 304 |
| v1 `Marshal` of the response | 0.57 µs | 3 | 448 |
| v2 `Marshal` of the response | 0.58 µs | 3 | 448 |

Built side by side, the v2-backed v1 `Unmarshal` took 1.1 to 1.3 µs and 7 allocations where the old implementation (`GOEXPERIMENT=nojsonv2`) took 1.8 to 2.2 µs and 18, while `Marshal` was the same within noise: the release notes' claim of "broadly at parity" for marshal and "significantly faster" for unmarshal, on this request. The strict `Decoder` costs more than `Unmarshal` because it allocates its own read buffer, which is the price of not copying the body first.

Two microseconds of JSON is noise next to the half-millisecond loopback round trip measured in the net/http lesson and the milliseconds a database query takes. JSON cost matters when payloads are large (a 5 MB export is several milliseconds and megabytes of garbage), when one request fans out into hundreds of internal calls, or when a profile says so. Then the answers are streaming (`Encoder` writing to the response directly, `jsontext` tokens), smaller responses, or a binary format between your own services, not a faster third-party JSON library by reflex.

## When to break the rules

- **Unknown fields from other services.** Reject unknown fields in requests to your API, where they are usually typos. When you decode responses from someone else's API, ignore them: a provider that adds a field must not break you.
- **Pass-through proxies.** A service that forwards JSON it does not understand should keep it as `json.RawMessage` (or `jsontext.Value`) rather than decoding and re-encoding, which loses number precision, member order and unknown members.
- **Hot internal endpoints.** Validation through a constructor allocates maps and strings; an internal batch endpoint called a million times a minute can validate with plain comparisons and skip the problem-details formatting.
- **An existing error format.** A public API that has documented `{"error": "..."}` for five years keeps it. Add a stable `code` beside the message; do not break integrators to adopt RFC 9457.

## How it fails in production

**Updates erase data.** Symptom: users report that saving one setting reset others; the audit log shows a PATCH that set fields nobody touched to empty values. Diagnosis: the update request struct has plain fields, and a client (often a new mobile version) started sending only changed fields. Fix: pointer fields or `Optional[T]` in a request struct of its own, a test that a PATCH with one field changes only that field, and a review rule against reusing the create struct for updates.

**Ids are off by one in the browser.** Symptom: a JavaScript client fetches `/orders/9007199254740993` and gets a 404 for an order that exists. Diagnosis: the API sends 64-bit ids as JSON numbers; the browser parsed them into float64 and rounded. The same happens in Go code that decodes into `map[string]any`. Fix: ids as strings in the API, `UseNumber` for any generic decoding, and integer fields for everything typed.

**The frontend crashes after a backend refactor.** Symptom: `TypeError: cannot read properties of null (reading 'length')` in the browser, starting with a deploy that "only changed internals". Diagnosis: a list that used to be built with `make` is now built with `var items []T` and `append`, and an empty result encodes as `null`. Fix: initialise every slice that reaches a response, snapshot-test response bodies for the empty case, or encode with v2.

**Internal details in error bodies.** Symptom: a penetration test report quoting a database hostname, a SQL fragment or a Go type name from a 500 or a 400. Diagnosis: `http.Error(w, err.Error(), …)` somewhere, often in a handler written before the shared boundary existed. Fix: every handler returns its error to `writeError`; a linter rule or a test that no 5xx body contains anything but the fixed message.

## What a reviewer flags

- **`json.NewDecoder(r.Body).Decode(&v)` with nothing around it.** Fix: `MaxBytesReader`, unknown fields rejected, the trailing-data check, or v2's `UnmarshalRead` with `RejectUnknownMembers`.
- **`http.Error(w, err.Error(), …)`.** Fix: return the error to the one function that maps it; only strings you wrote reach the client.
- **One struct for create, update and response.** Fix: a type per operation; pointers or `Optional[T]` for updates; `json:"-"` or a separate response type for secrets.
- **Errors matched with `==` or by their text.** Fix: `errors.Is` and `errors.As`, with sentinels and types exported by the domain.
- **A 64-bit id as a JSON number, or decoding into `map[string]any`.** Fix: string ids; `UseNumber`; typed structs.
- **`omitempty` on a `time.Time`, a struct or a number that may legitimately be zero.** Fix: `omitzero`, or a pointer.
- **`time.Duration` in a response.** Fix: an integer with the unit in its name, or a string.
- **A nil slice that can reach a response.** Fix: initialise it, or encode with v2.
- **Validation errors that name Go fields.** Fix: errors keyed by JSON name, from a constructor or a translated validator.
- **Statuses chosen per handler.** Fix: one mapping, one table of codes, a test per domain error.

## Exercises

Both exercises call handlers through `ServeHTTP` with `httptest.NewRecorder`, so they run in the sandbox exactly as they would in a test on your machine.

```exercise
id: patch-that-changes-only-what-was-sent
title: "Fix it: a PATCH that erases what it was not sent"
prompt: |
  `UpdateUser` handles `PATCH /users/{id}`: the client sends only the
  fields it wants to change. It has the four decoding bugs from the start
  of this lesson. Changing the age erases the name and email. A typo in a
  member name (`agee`) succeeds and wipes the user. A body holding a second
  JSON value after the first is accepted. Bodies of any size are read. And
  a body with the wrong type gets the decoder's own message, Go type names
  included.

  Fix it so that:

  - only the fields present in the body change, and a field can still be
    set to its zero value (`{"age": 0}` sets the age to 0);
  - unknown members, a second value or garbage after the object, and the
    wrong JSON types are rejected with 400, bodies over `MaxBodyBytes` with
    413, and a rejected request changes nothing;
  - error bodies are messages you wrote: nothing from the decoder's error
    text.

  Done when the tests pass.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"encoding/json"
    	"net/http"
    	"sync"
    )

    // MaxBodyBytes is the largest request body UpdateUser accepts.
    const MaxBodyBytes = 1 << 10

    type User struct {
    	Name  string `json:"name"`
    	Email string `json:"email"`
    	Age   int    `json:"age"`
    }

    // Store holds users in memory.
    type Store struct {
    	mu    sync.Mutex
    	users map[string]User
    }

    func NewStore(users map[string]User) *Store { return &Store{users: users} }

    func (s *Store) Get(id string) (User, bool) {
    	s.mu.Lock()
    	defer s.mu.Unlock()
    	u, ok := s.users[id]
    	return u, ok
    }

    func (s *Store) Put(id string, u User) {
    	s.mu.Lock()
    	defer s.mu.Unlock()
    	s.users[id] = u
    }

    // UserPatch is the body of PATCH /users/{id}. Every field is optional, and
    // only the fields present in the body change.
    type UserPatch struct {
    	Name  string `json:"name"`
    	Email string `json:"email"`
    	Age   int    `json:"age"`
    }

    // UpdateUser handles PATCH /users/{id}.
    func UpdateUser(s *Store) http.HandlerFunc {
    	return func(w http.ResponseWriter, r *http.Request) {
    		id := r.PathValue("id")
    		u, ok := s.Get(id)
    		if !ok {
    			http.Error(w, "no such user", http.StatusNotFound)
    			return
    		}
    		var p UserPatch
    		if err := json.NewDecoder(r.Body).Decode(&p); err != nil {
    			http.Error(w, err.Error(), http.StatusBadRequest)
    			return
    		}
    		u.Name, u.Email, u.Age = p.Name, p.Email, p.Age
    		s.Put(id, u)
    		w.Header().Set("Content-Type", "application/json")
    		json.NewEncoder(w).Encode(u)
    	}
    }
test_file:
  go: |
    package exercise

    import (
    	"fmt"
    	"net/http"
    	"net/http/httptest"
    	"strings"
    	"testing"
    )

    var ada = User{Name: "Ada", Email: "ada@example.com", Age: 36}

    // patch sends body as PATCH /users/7 to a store holding Ada as user 7, and
    // returns the response and what the store holds afterwards.
    func patch(t *testing.T, body string) (*httptest.ResponseRecorder, User) {
    	t.Helper()
    	s := NewStore(map[string]User{"7": ada})
    	req := httptest.NewRequest("PATCH", "/users/7", strings.NewReader(body))
    	req.Header.Set("Content-Type", "application/json")
    	req.SetPathValue("id", "7")
    	rec := httptest.NewRecorder()
    	UpdateUser(s).ServeHTTP(rec, req)
    	u, _ := s.Get("7")
    	return rec, u
    }

    // rejected checks that body got the wanted status and left the user alone.
    func rejected(t *testing.T, body string, want int) {
    	t.Helper()
    	rec, u := patch(t, body)
    	if rec.Code != want {
    		t.Errorf("PATCH %.60s: status %d, want %d", body, rec.Code, want)
    	}
    	if u != ada {
    		t.Errorf("PATCH %.60s changed the user to %.120s; a rejected request must change nothing", body, fmt.Sprintf("%+v", u))
    	}
    }

    func TestChangesOnlyTheFieldsSent(t *testing.T) {
    	rec, u := patch(t, `{"age": 37}`)
    	want := User{Name: "Ada", Email: "ada@example.com", Age: 37}
    	if rec.Code != http.StatusOK || u != want {
    		t.Errorf(`PATCH {"age": 37}: status %d, user %+v; want 200, %+v`, rec.Code, u, want)
    	}
    }

    func TestCanSetAFieldToItsZeroValue(t *testing.T) {
    	rec, u := patch(t, `{"age": 0, "email": ""}`)
    	want := User{Name: "Ada", Email: "", Age: 0}
    	if rec.Code != http.StatusOK || u != want {
    		t.Errorf(`PATCH {"age": 0, "email": ""}: status %d, user %+v; want 200, %+v`, rec.Code, u, want)
    	}
    }

    func TestRejectsUnknownFields(t *testing.T) {
    	rejected(t, `{"agee": 37}`, http.StatusBadRequest)
    }

    func TestRejectsTrailingData(t *testing.T) {
    	rejected(t, `{"age": 37}{"name": "Mallory"}`, http.StatusBadRequest)
    	rejected(t, `{"age": 37} and more`, http.StatusBadRequest)
    }

    func TestRejectsOversizedBodies(t *testing.T) {
    	rejected(t, `{"name": "`+strings.Repeat("a", 2*MaxBodyBytes)+`"}`, http.StatusRequestEntityTooLarge)
    }

    func TestBadRequestsDoNotLeakGoInternals(t *testing.T) {
    	rejected(t, `{"age": "37"}`, http.StatusBadRequest)
    	rec, _ := patch(t, `{"age": "37"}`)
    	for _, leak := range []string{"Go struct", "UserPatch", "json:"} {
    		if strings.Contains(rec.Body.String(), leak) {
    			t.Errorf("400 body %q contains %q: write a message for the client, not the decoder's error", rec.Body.String(), leak)
    		}
    	}
    }

    func TestUnknownUserIs404(t *testing.T) {
    	s := NewStore(map[string]User{})
    	req := httptest.NewRequest("PATCH", "/users/8", strings.NewReader(`{"age": 1}`))
    	req.SetPathValue("id", "8")
    	rec := httptest.NewRecorder()
    	UpdateUser(s).ServeHTTP(rec, req)
    	if rec.Code != http.StatusNotFound {
    		t.Errorf("PATCH /users/8 with no user 8: status %d, want 404", rec.Code)
    	}
    }
hints:
  - "A plain `int` field cannot tell `{}` from `{\"age\": 0}`. What field type has a value meaning \"not sent\"?"
  - "`json.Decoder` has a method that turns unknown members into an error, and `http.MaxBytesReader` limits what it can read. Which error type does that limit produce?"
  - "After the first `Decode`, the body is finished only if a second `Decode` returns `io.EOF`."
```

```exercise
id: one-place-for-errors
title: "Make it idiomatic: map every error in one place"
prompt: |
  The three order handlers each turn their own errors into responses: each
  one checks for `ErrNotFound`, `ErrAlreadyShipped` or `*InvalidError`
  with `errors.Is` or `errors.As`, writes a status and an error body, and
  logs and writes a 500 for anything else. Every test passes: the statuses
  and codes are right and no 500 leaks the internal error. But the mapping
  exists three times, and the next handler will make it four, slightly
  different.

  Refactor so that one function turns any error into a response, and every
  handler hands its errors to it: the shape from this lesson and the
  previous one, where handlers return an error to an adapter (or call the
  mapper) and never choose an error status themselves. Keep `Routes`, the
  response bodies and `Logf`.

  Done when the tests still pass and the checks are quiet: this exercise
  forbids matching `ErrNotFound` (or writing `StatusNotFound`) in more than
  one place, and writing `StatusInternalServerError` or calling `Logf` in
  more than one place.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"encoding/json"
    	"errors"
    	"net/http"
    )

    var (
    	ErrNotFound       = errors.New("order not found")
    	ErrAlreadyShipped = errors.New("order already shipped")
    )

    // InvalidError reports a field the client sent with a bad value.
    type InvalidError struct {
    	Field  string
    	Reason string
    }

    func (e *InvalidError) Error() string { return e.Field + ": " + e.Reason }

    type Order struct {
    	ID       string `json:"id"`
    	Item     string `json:"item"`
    	Quantity int    `json:"quantity"`
    }

    // Orders is the domain service behind the handlers.
    type Orders interface {
    	Get(id string) (Order, error)
    	Cancel(id string) error
    	Create(item string, quantity int) (Order, error)
    }

    // Logf records an internal error. The service sets it to its logger.
    var Logf = func(format string, args ...any) {}

    type errorBody struct {
    	Code    string `json:"code"`
    	Message string `json:"message"`
    }

    func writeJSON(w http.ResponseWriter, status int, v any) {
    	w.Header().Set("Content-Type", "application/json")
    	w.WriteHeader(status)
    	json.NewEncoder(w).Encode(v)
    }

    func getOrder(orders Orders) http.HandlerFunc {
    	return func(w http.ResponseWriter, r *http.Request) {
    		o, err := orders.Get(r.PathValue("id"))
    		if errors.Is(err, ErrNotFound) {
    			writeJSON(w, http.StatusNotFound, errorBody{"not_found", "order not found"})
    			return
    		}
    		if err != nil {
    			Logf("get order: %v", err)
    			writeJSON(w, http.StatusInternalServerError, errorBody{"internal", "internal error"})
    			return
    		}
    		writeJSON(w, http.StatusOK, o)
    	}
    }

    func cancelOrder(orders Orders) http.HandlerFunc {
    	return func(w http.ResponseWriter, r *http.Request) {
    		err := orders.Cancel(r.PathValue("id"))
    		if errors.Is(err, ErrNotFound) {
    			writeJSON(w, http.StatusNotFound, errorBody{"not_found", "order not found"})
    			return
    		}
    		if errors.Is(err, ErrAlreadyShipped) {
    			writeJSON(w, http.StatusConflict, errorBody{"already_shipped", "order already shipped"})
    			return
    		}
    		if err != nil {
    			Logf("cancel order: %v", err)
    			writeJSON(w, http.StatusInternalServerError, errorBody{"internal", "internal error"})
    			return
    		}
    		w.WriteHeader(http.StatusNoContent)
    	}
    }

    func createOrder(orders Orders) http.HandlerFunc {
    	return func(w http.ResponseWriter, r *http.Request) {
    		var req struct {
    			Item     string `json:"item"`
    			Quantity int    `json:"quantity"`
    		}
    		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
    			writeJSON(w, http.StatusBadRequest, errorBody{"bad_request", "body must be a JSON object"})
    			return
    		}
    		o, err := orders.Create(req.Item, req.Quantity)
    		var invalid *InvalidError
    		if errors.As(err, &invalid) {
    			writeJSON(w, http.StatusUnprocessableEntity, errorBody{"invalid", invalid.Error()})
    			return
    		}
    		if err != nil {
    			Logf("create order: %v", err)
    			writeJSON(w, http.StatusInternalServerError, errorBody{"internal", "internal error"})
    			return
    		}
    		writeJSON(w, http.StatusCreated, o)
    	}
    }

    // Routes returns the service's routes.
    func Routes(orders Orders) http.Handler {
    	mux := http.NewServeMux()
    	mux.Handle("GET /orders/{id}", getOrder(orders))
    	mux.Handle("POST /orders/{id}/cancel", cancelOrder(orders))
    	mux.Handle("POST /orders", createOrder(orders))
    	return mux
    }
test_file:
  go: |
    package exercise

    import (
    	"encoding/json"
    	"errors"
    	"fmt"
    	"net/http/httptest"
    	"strings"
    	"testing"
    )

    // fakeOrders returns err from every call, or a fixed order when err is nil.
    type fakeOrders struct{ err error }

    func (f fakeOrders) Get(id string) (Order, error) {
    	return Order{ID: id, Item: "tea", Quantity: 2}, f.err
    }
    func (f fakeOrders) Cancel(id string) error { return f.err }
    func (f fakeOrders) Create(item string, quantity int) (Order, error) {
    	return Order{ID: "o1", Item: item, Quantity: quantity}, f.err
    }

    type call struct{ method, target, body string }

    var (
    	get    = call{"GET", "/orders/o1", ""}
    	cancel = call{"POST", "/orders/o1/cancel", ""}
    	create = call{"POST", "/orders", `{"item": "tea", "quantity": 2}`}
    )

    // send makes one request through Routes and returns the status, the error
    // code in the body (if any), the raw body and every line logged by Logf.
    func send(t *testing.T, err error, c call) (status int, code, body string, logged []string) {
    	t.Helper()
    	Logf = func(format string, args ...any) { logged = append(logged, fmt.Sprintf(format, args...)) }
    	defer func() { Logf = func(string, ...any) {} }()
    	rec := httptest.NewRecorder()
    	Routes(fakeOrders{err}).ServeHTTP(rec, httptest.NewRequest(c.method, c.target, strings.NewReader(c.body)))
    	var e struct {
    		Code string `json:"code"`
    	}
    	json.Unmarshal(rec.Body.Bytes(), &e)
    	return rec.Code, e.Code, rec.Body.String(), logged
    }

    func TestSuccess(t *testing.T) {
    	for c, want := range map[call]int{get: 200, cancel: 204, create: 201} {
    		if status, _, body, _ := send(t, nil, c); status != want {
    			t.Errorf("%s %s = %d %s, want %d", c.method, c.target, status, body, want)
    		}
    	}
    }

    func TestNotFoundIs404Everywhere(t *testing.T) {
    	for _, c := range []call{get, cancel} {
    		if status, code, body, _ := send(t, fmt.Errorf("loading o1: %w", ErrNotFound), c); status != 404 || code != "not_found" {
    			t.Errorf("%s %s when the order does not exist = %d %s, want 404 with code not_found", c.method, c.target, status, body)
    		}
    	}
    }

    func TestAlreadyShippedIs409(t *testing.T) {
    	if status, code, body, _ := send(t, ErrAlreadyShipped, cancel); status != 409 || code != "already_shipped" {
    		t.Errorf("cancelling a shipped order = %d %s, want 409 with code already_shipped", status, body)
    	}
    }

    func TestInvalidInputIs422(t *testing.T) {
    	err := &InvalidError{Field: "quantity", Reason: "must be at least 1"}
    	status, code, body, _ := send(t, err, create)
    	if status != 422 || code != "invalid" || !strings.Contains(body, "quantity") {
    		t.Errorf("creating with a bad quantity = %d %s, want 422 with code invalid naming the field", status, body)
    	}
    }

    func TestInternalErrorsAreLoggedOnceAndNeverSent(t *testing.T) {
    	secret := errors.New("dial tcp 10.0.4.7:5432: connection refused")
    	for _, c := range []call{get, cancel, create} {
    		status, code, body, logged := send(t, fmt.Errorf("query: %w", secret), c)
    		if status != 500 || code != "internal" {
    			t.Errorf("%s %s with a broken database = %d %s, want 500 with code internal", c.method, c.target, status, body)
    		}
    		if strings.Contains(body, "10.0.4.7") {
    			t.Errorf("%s %s: the 500 body %q leaks the internal error", c.method, c.target, body)
    		}
    		if len(logged) != 1 || !strings.Contains(logged[0], "10.0.4.7") {
    			t.Errorf("%s %s: logged %q, want exactly one line containing the internal error", c.method, c.target, logged)
    		}
    	}
    }
forbid:
  - pattern: '(?s)ErrNotFound\).*ErrNotFound\)|StatusNotFound.*StatusNotFound'
    message: "ErrNotFound is turned into a 404 in more than one place. Map each domain error to its response once, in a single function that every handler sends its errors to."
  - pattern: '(?s)StatusInternalServerError.*StatusInternalServerError|Logf\(.*Logf\('
    message: "More than one place logs and writes the 500. Unexpected errors should reach one function, which logs them once and sends the fixed message."
hints:
  - "Start with a `writeError(w, r, err)` that holds every case from the three handlers, once."
  - "A handler type `func(w http.ResponseWriter, r *http.Request) error` with a `ServeHTTP` method lets each handler simply `return err`."
  - "A malformed body is an error too: give it a type the mapper recognises, so the 400 is written in the same place."
```

## Senior signals

- You decode request bodies with a size limit, unknown fields rejected and a check for exactly one value, and you know which of those `json.Unmarshal`, `Decoder` and v2 give you for free.
- You can say why a plain field cannot tell absent from zero, and pick pointers, `Optional[T]` or separate request types for an update from what the API must distinguish.
- You design ids, times and durations for the client that reads them: strings for 64-bit ids, RFC 3339 times, units in duration names.
- You treat `null` against `[]` as part of the API contract, and know that v1 and v2 differ on it.
- You know what `encoding/json/v2` changed in Go 1.27, use its stricter decoding in new code, and treat a switch of an existing API's encoder as a contract change.
- You parse request bodies into domain types that cannot be invalid, and keep tag validators for shallow checks with translated errors.
- Every error becomes a response in one function: `errors.Is`/`errors.As` against domain errors, stable codes, problem details, 5xx logged once with the request id and never sent.
- You can compare that boundary with Rust's `IntoResponse` and say what the Go version needs from review and tests that Rust gets from the compiler.

## Check yourself

```quiz
- q: |-
    What does this print?

    ```go
    u := User{Name: "Ada", Age: 36}
    var patch User
    json.Unmarshal([]byte(`{"age": 37}`), &patch)
    u.Name, u.Age = patch.Name, patch.Age
    fmt.Printf("%+v\n", u)
    ```
  options: ["`{Name:Ada Age:37}`", "`{Name:Ada Age:36}`, because Unmarshal reports a missing field", "`{Name:<nil> Age:37}`", "`{Name: Age:37}`"]
  answer: 3
  explanation: >-
    Unmarshal only writes the fields whose members are present, so patch.Name keeps its zero value, the empty string, and copying it erases Ada's name. Missing members are not an error, and a string field has no nil. A PATCH needs pointer fields (nil means not sent) or an Optional type, and a struct of its own.
- q: |-
    What does this print?

    ```go
    var t Transfer
    err := json.Unmarshal([]byte(`{"to": "alice", "TO": "mallory", "amount": 10}`), &t)
    fmt.Println(t.To, err)
    ```
  options: ["`alice <nil>`, because only the exact tag name matches", "`mallory <nil>`, because names match case-insensitively", "`alice` and an error about the unknown member `TO`", "An error about the duplicate member `to`"]
  answer: 1
  explanation: >-
    encoding/json (v1) matches member names to fields case-insensitively, so both "to" and "TO" decode into To, and the last one wins. Duplicates are not an error in v1, and DisallowUnknownFields would not help, because TO is not unknown. encoding/json/v2 matches case-sensitively and rejects duplicate names, which is one reason to decode requests with it on Go 1.27.
- q: |-
    A handler decodes the request body like this. What does it print for the body shown?

    ```go
    body := strings.NewReader(`{"amount": 10} {"amount": 99999}`)
    var req struct {
    	Amount int `json:"amount"`
    }
    err := json.NewDecoder(body).Decode(&req)
    fmt.Println(req.Amount, err)
    ```
  options: ["`10 <nil>`", "`99999 <nil>`", "`0` and an error about the second value", "`10` and an error about trailing data"]
  answer: 0
  explanation: >-
    A Decoder reads one value from a stream and stops; the rest is never examined, so the first object decodes and the error is nil. json.Unmarshal would have rejected the input ("invalid character after top-level value"). With a Decoder, check that a second Decode returns io.EOF, or use v2's UnmarshalRead, which rejects trailing data.
- q: |-
    What does this program print?

    ```go
    func matching(all []string, prefix string) []string {
    	var out []string
    	for _, s := range all {
    		if strings.HasPrefix(s, prefix) {
    			out = append(out, s)
    		}
    	}
    	return out
    }

    func main() {
    	b, _ := json.Marshal(Page{Items: matching([]string{"tea", "toast"}, "z")})
    	fmt.Println(string(b))
    }
    ```
  options: ["`{\"items\":null}`", "`{\"items\":[\"\"]}`", "`{}`, because the slice is empty", "`{\"items\":[]}`"]
  answer: 0
  explanation: >-
    Nothing matched, so nothing was appended and out is still a nil slice, which v1 encodes as null. A client that reads items.length then throws. Fields are only omitted with omitempty or omitzero. Initialise the slice with make([]string, 0) where the response is built, or encode with encoding/json/v2, which writes nil slices as [].
- q: |-
    A reviewer reads this handler. What do they ask for?

    ```go
    func getOrder(orders Orders) http.HandlerFunc {
    	return func(w http.ResponseWriter, r *http.Request) {
    		o, err := orders.Get(r.PathValue("id"))
    		if err != nil {
    			http.Error(w, err.Error(), http.StatusInternalServerError)
    			return
    		}
    		fmt.Fprintln(w, o.ID)
    	}
    }
    ```
  options: ["Use `log.Fatal(err)` so the failure cannot go unnoticed", "Wrap the error with `%w` before writing it, so callers can unwrap it", "Return 404 for every error, since most failures are missing orders", "Send the error to one mapper: 404 for not found, a fixed 500 for the rest"]
  answer: 3
  explanation: >-
    err.Error() sends whatever the store wrote (hostnames, SQL, type names) to the client, and every error, including "not found", becomes a 500. The fix is the shared boundary: return the error to one function that matches domain errors with errors.Is and errors.As, logs unexpected ones once and sends a fixed message. Wrapping does not change what the client sees, 404 for everything hides outages, and log.Fatal kills the server.
- q: >-
    A Go 1.27 service switches its response encoding from encoding/json to encoding/json/v2 with default options. Which change can break existing clients?
  options: ["Nil slices now encode as `[]` instead of `null`", "Times are no longer encoded as RFC 3339 strings", "Map values are now encoded as JSON arrays", "Integer fields are now encoded as quoted strings"]
  answer: 0
  explanation: >-
    v2 writes nil slices and maps as [] and {}, so a client that tested for null sees different output; v2 also stops escaping HTML, stops sorting map keys, and errors on time.Duration. Times stay RFC 3339, maps stay objects, and numbers are quoted only with the string option. A switch of an existing API's encoder is a contract change: snapshot responses before and after.
```
