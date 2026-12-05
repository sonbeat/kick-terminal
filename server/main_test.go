package main

import (
	"context"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/minio/minio-go/v7"
	"github.com/minio/minio-go/v7/pkg/credentials"
)

func testSrv() *srv {
	return &srv{
		secret:       []byte(strings.Repeat("k", 32)),
		vaultSecret:  []byte(strings.Repeat("v", 32)),
		allowed:      []string{"@kick.vn", "a@x.com"},
		admins:       []string{"boss@x.com"},
		clientID:     "cid",
		clientSecret: "sec",
		webURL:       "https://term.test",
	}
}

func TestToken(t *testing.T) {
	s := testSrv()
	tok := s.sign("u:a@x.com", time.Hour)
	if e, ok := s.verify(tok, "u:"); !ok || e != "a@x.com" {
		t.Fatal("token hợp lệ bị từ chối")
	}
	if _, ok := s.verify(tok, "s:"); ok {
		t.Fatal("token phiên dùng làm state được")
	}
	if _, ok := s.verify(tok+"x", "u:"); ok {
		t.Fatal("chữ ký sai vẫn qua")
	}
	if _, ok := s.verify(s.sign("u:a@x.com", -time.Hour), "u:"); ok {
		t.Fatal("token hết hạn vẫn qua")
	}
	other := testSrv()
	other.secret = []byte(strings.Repeat("z", 32))
	if _, ok := other.verify(tok, "u:"); ok {
		t.Fatal("secret khác vẫn qua")
	}
	redirect := "http://127.0.0.1:5000/cb?x=1|2"
	if r, ok := s.verify(s.sign("s:"+redirect, time.Minute), "s:"); !ok || r != redirect {
		t.Fatal("state hỏng:", r)
	}
}

func TestLang(t *testing.T) {
	r := httptest.NewRequest("GET", "/", nil)
	if tr(r, "vi", "en") != "vi" {
		t.Fatal("mặc định phải tiếng Việt")
	}
	r.Header.Set("Accept-Language", "en")
	if tr(r, "vi", "en") != "en" || !redirEn("http://127.0.0.1:5/cb?lang=en") || redirEn("kickterm://auth") {
		t.Fatal("chọn ngôn ngữ sai")
	}
}

func TestRedirect(t *testing.T) {
	for raw, want := range map[string]bool{
		"kickterm://auth":               true,
		"http://127.0.0.1:53111/cb":     true,
		"http://localhost:8000/":        true,
		"http://127.0.0.1/cb":           false,
		"https://evil.com/cb":           false,
		"http://127.0.0.1.evil.com:80/": false,
		"javascript:alert(1)":           false,
		"":                              false,
	} {
		if okRedirect(raw) != want {
			t.Errorf("%q: muốn %v", raw, want)
		}
	}
}

func TestAllowed(t *testing.T) {
	s := testSrv()
	for email, want := range map[string]bool{
		"a@x.com":      true,
		"ai@kick.vn":   true,
		"boss@x.com":   true,
		"b@x.com":      false,
		"x@notkick.vn": false,
		"@kick.vn":     false,
	} {
		if s.isAllowed(email) != want {
			t.Errorf("%s: muốn %v", email, want)
		}
	}
	s.allowed = nil
	if s.isAllowed("a@x.com") || !s.isAllowed("boss@x.com") {
		t.Error("ALLOWED_EMAILS trống thì chỉ admin")
	}
}

// Chạy với MinIO: docker run -d --rm -p 9000:9000 minio/minio server /data; TEST_S3=127.0.0.1:9000 go test
func TestVaultE2E(t *testing.T) {
	ep := os.Getenv("TEST_S3")
	if ep == "" {
		t.Skip("đặt TEST_S3=127.0.0.1:9000 để chạy với MinIO")
	}
	s := testSrv()
	s.bucket = "kick-test"
	var err error
	s.store, err = minio.New(ep, &minio.Options{Creds: credentials.NewStaticV4("minioadmin", "minioadmin", "")})
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	if ok, _ := s.store.BucketExists(ctx, s.bucket); !ok {
		if err := s.store.MakeBucket(ctx, s.bucket, minio.MakeBucketOptions{}); err != nil {
			t.Fatal(err)
		}
	}
	ts := httptest.NewServer(s.routes())
	defer ts.Close()
	client := &http.Client{CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	call := func(method, path, email, body string) (int, string) {
		req, _ := http.NewRequest(method, ts.URL+path, strings.NewReader(body))
		if email != "" {
			req.Header.Set("Authorization", "Bearer "+s.sign("u:"+email, time.Hour))
		}
		res, err := client.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		defer res.Body.Close()
		b, _ := io.ReadAll(res.Body)
		if res.StatusCode == 302 {
			return 302, res.Header.Get("Location")
		}
		return res.StatusCode, string(b)
	}
	expect := func(code int, got int, body string, what string) {
		t.Helper()
		if got != code {
			t.Fatalf("%s: muốn %d, được %d %s", what, code, got, body)
		}
	}
	vault := `{"v":1,"salt":"c2FsdA==","iter":600000,"data":"ZGF0YQ=="}`

	c, b := call("GET", "/api/v1/vault", "", "")
	expect(401, c, b, "không token")
	req, _ := http.NewRequest("GET", ts.URL+"/api/v1/vault", nil)
	req.Header.Set("Accept-Language", "en")
	if res, err := client.Do(req); err != nil {
		t.Fatal(err)
	} else if eb, _ := io.ReadAll(res.Body); !strings.Contains(string(eb), "Not signed in") {
		t.Fatal("lỗi tiếng Anh:", string(eb))
	}
	c, b = call("GET", "/api/v1/vault", "c@y.com", "")
	expect(401, c, b, "email ngoài allowlist")
	s.store.RemoveObject(ctx, s.bucket, vaultKey("a@x.com"), minio.RemoveObjectOptions{})
	c, b = call("GET", "/api/v1/vault", "a@x.com", "")
	expect(404, c, b, "chưa có vault")
	c, b = call("PUT", "/api/v1/vault", "a@x.com", "rác")
	expect(400, c, b, "vault rác")
	c, b = call("PUT", "/api/v1/vault", "a@x.com", vault)
	expect(200, c, b, "lưu vault")
	c, b = call("GET", "/api/v1/vault", "a@x.com", "")
	expect(200, c, b, "đọc vault")
	if b != vault {
		t.Fatal("vault đọc ra khác:", b)
	}
	c, b = call("GET", "/api/v1/vault", "ai@kick.vn", "")
	expect(404, c, b, "account khác không thấy vault của a")
	c, k1 := call("GET", "/api/v1/vault/key", "a@x.com", "")
	expect(200, c, k1, "khoá vault")
	_, k2 := call("GET", "/api/v1/vault/key", "a@x.com", "")
	_, k3 := call("GET", "/api/v1/vault/key", "ai@kick.vn", "")
	if k1 != k2 || k1 == k3 || len(k1) < 70 {
		t.Fatal("khoá vault phải cố định theo account, khác account khác khoá:", k1, k3)
	}
	c, b = call("GET", "/api/v1/vault/key", "", "")
	expect(401, c, b, "khoá vault không token")
	c, b = call("GET", "/api/v1/me", "boss@x.com", "")
	expect(200, c, b, "me")
	if !strings.Contains(b, `"is_admin":true`) {
		t.Fatal("me thiếu is_admin:", b)
	}
	c, b = call("GET", "/api/v1/admin/accounts", "a@x.com", "")
	expect(403, c, b, "user thường vào admin")
	c, b = call("GET", "/api/v1/admin/accounts", "boss@x.com", "")
	expect(200, c, b, "admin xem account")
	if !strings.Contains(b, `"a@x.com"`) {
		t.Fatal("danh sách thiếu a@x.com:", b)
	}
	c, b = call("DELETE", "/api/v1/admin/accounts/a@x.com", "boss@x.com", "")
	expect(200, c, b, "admin xoá vault")
	c, b = call("GET", "/api/v1/vault", "a@x.com", "")
	expect(404, c, b, "vault đã xoá")
	c, b = call("GET", "/api/v1/auth/google?redirect=https://evil.com", "", "")
	expect(400, c, b, "redirect lạ")
	c, b = call("GET", "/api/v1/auth/google?redirect=kickterm://auth", "", "")
	expect(302, c, b, "bắt đầu đăng nhập")
	if !strings.HasPrefix(b, "https://accounts.google.com/") || !strings.Contains(b, "redirect_uri=https%3A%2F%2Fterm.test%2Fapi%2Fv1%2Fauth%2Fgoogle%2Fcallback") {
		t.Fatal("URL Google sai:", b)
	}
	c, b = call("GET", "/api/v1/auth/google/callback?state=gia", "", "")
	expect(400, c, b, "state giả")
	c, b = call("GET", "/api/v1/auth/google/callback?state="+s.sign("s:kickterm://auth", time.Minute), "", "")
	expect(302, c, b, "huỷ đăng nhập")
	if !strings.HasPrefix(b, "kickterm://auth?error=") {
		t.Fatal("huỷ phải quay về app kèm error:", b)
	}
	_, b = call("GET", "/api/v1/auth/google/callback?state="+s.sign("s:kickterm://auth?lang=en", time.Minute), "", "")
	if !strings.Contains(b, "error=Sign-in+cancelled") {
		t.Fatal("huỷ tiếng Anh:", b)
	}
}
