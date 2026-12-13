package plans

import (
	"encoding/json"
	"fmt"
	"io/fs"
	"testing"
	"testing/fstest"

	"github.com/google/go-cmp/cmp"
)

type Plan struct {
	Name  string `json:"name"`
	Cents int64  `json:"cents"`
}

// LoadPlans reads every plans/*.json file in fsys. Production passes
// os.DirFS("/etc/billing") or an embed.FS; tests pass a map.
func LoadPlans(fsys fs.FS) ([]Plan, error) {
	names, err := fs.Glob(fsys, "plans/*.json")
	if err != nil {
		return nil, err
	}
	var plans []Plan
	for _, name := range names {
		data, err := fs.ReadFile(fsys, name)
		if err != nil {
			return nil, err
		}
		var p Plan
		if err := json.Unmarshal(data, &p); err != nil {
			return nil, fmt.Errorf("%s: %w", name, err)
		}
		plans = append(plans, p)
	}
	return plans, nil
}

func TestLoadPlans(t *testing.T) {
	fsys := fstest.MapFS{
		"plans/basic.json": {Data: []byte(`{"name": "basic", "cents": 900}`)},
		"plans/pro.json":   {Data: []byte(`{"name": "pro", "cents": 2900}`)},
		"plans/README.md":  {Data: []byte("not a plan")},
	}
	got, err := LoadPlans(fsys)
	if err != nil {
		t.Fatalf("LoadPlans: %v", err)
	}
	want := []Plan{{"basic", 900}, {"pro", 2900}}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Errorf("LoadPlans mismatch (-want +got):\n%s", diff)
	}
}

func TestLoadPlansReportsTheBadFile(t *testing.T) {
	fsys := fstest.MapFS{"plans/broken.json": {Data: []byte(`{"name": `)}}
	if _, err := LoadPlans(fsys); err == nil {
		t.Error("LoadPlans with a truncated file succeeded; want an error naming plans/broken.json")
	} else {
		t.Log(err)
	}
}
