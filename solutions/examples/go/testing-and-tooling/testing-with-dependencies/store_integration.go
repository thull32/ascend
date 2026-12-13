package store

import (
	"context"
	"errors"
	"flag"
	"fmt"
	"log"
	"os"
	"testing"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"
	"github.com/testcontainers/testcontainers-go"
	"github.com/testcontainers/testcontainers-go/modules/postgres"
)

var ErrDuplicate = errors.New("already exists")

// DBTX is satisfied by *pgxpool.Pool and by pgx.Tx, so the same store runs
// on the pool in production and inside a test's transaction.
type DBTX interface {
	Exec(ctx context.Context, sql string, args ...any) (pgconn.CommandTag, error)
	QueryRow(ctx context.Context, sql string, args ...any) pgx.Row
}

type Store struct{ db DBTX }

func (s *Store) CreateCustomer(ctx context.Context, id, email string) error {
	_, err := s.db.Exec(ctx, "INSERT INTO customers (id, email) VALUES ($1, $2)", id, email)
	var pgErr *pgconn.PgError
	if errors.As(err, &pgErr) && pgErr.Code == "23505" { // unique_violation
		return fmt.Errorf("customer %s <%s>: %w", id, email, ErrDuplicate)
	}
	return err
}

const schema = `CREATE TABLE IF NOT EXISTS customers (id text PRIMARY KEY, email text UNIQUE NOT NULL)`

var testDB *pgxpool.Pool // shared by every test in the package

func TestMain(m *testing.M) {
	flag.Parse()
	if testing.Short() {
		m.Run() // integration tests skip themselves
		return
	}
	ctx := context.Background()
	url := os.Getenv("TEST_DATABASE_URL") // a shared local instance or a CI service
	if url == "" {
		pg, err := postgres.Run(ctx, "postgres:17-alpine",
			postgres.WithDatabase("app"),
			postgres.WithPassword("test"),
			postgres.BasicWaitStrategies(),
		)
		if err != nil {
			log.Fatalf("starting Postgres: %v", err)
		}
		defer testcontainers.TerminateContainer(pg)
		if url, err = pg.ConnectionString(ctx, "sslmode=disable"); err != nil {
			log.Fatal(err)
		}
	}
	pool, err := pgxpool.New(ctx, url)
	if err != nil {
		log.Fatal(err)
	}
	defer pool.Close()
	if _, err := pool.Exec(ctx, schema); err != nil {
		log.Fatalf("migrating: %v", err)
	}
	testDB = pool
	m.Run()
}

// testTx returns a transaction that is rolled back when the test ends, so
// each test sees the migrated schema and none of the other tests' rows.
func testTx(t *testing.T) pgx.Tx {
	t.Helper()
	if testing.Short() {
		t.Skip("integration test: needs Postgres")
	}
	tx, err := testDB.Begin(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	// t.Context() is already cancelled when cleanups run.
	t.Cleanup(func() { tx.Rollback(context.Background()) })
	return tx
}

func TestCreateCustomerRejectsADuplicateEmail(t *testing.T) {
	t.Parallel()
	s := &Store{db: testTx(t)}
	if err := s.CreateCustomer(t.Context(), "cus-1", "ada@example.com"); err != nil {
		t.Fatalf("CreateCustomer(cus-1): %v", err)
	}
	err := s.CreateCustomer(t.Context(), "cus-2", "ada@example.com")
	if !errors.Is(err, ErrDuplicate) {
		t.Errorf("CreateCustomer(cus-2) with a taken email = %v, want ErrDuplicate", err)
	}
}

func TestCreateCustomerAcceptsTheSameEmailInAnotherTest(t *testing.T) {
	t.Parallel()
	s := &Store{db: testTx(t)}
	if err := s.CreateCustomer(t.Context(), "cus-1", "ada@example.com"); err != nil {
		t.Errorf("CreateCustomer(cus-1): %v (did another test's row leak?)", err)
	}
}
