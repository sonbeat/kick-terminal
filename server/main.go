package main

import (
	"bytes"
	"context"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"log"
	"net/http"
	"net/url"
	"os"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/minio/minio-go/v7"
	"github.com/minio/minio-go/v7/pkg/credentials"
)

const (
	tokenTTL  = 365 * 24 * time.Hour
	maxVault  = 5 << 20
	googleISS = "https://accounts.google.com"
)

type srv struct {
	webURL, clientID, clientSecret string
	secret, vaultSecret            []byte
	allowed, admins                []string
	store                          *minio.Client
	bucket                         string
	http                           *http.Client
}

func env(k string) string { return strings.Trim(strings.TrimSpace(os.Getenv(k)), `"'`) }

func list(k string) []string {
	var out []string
	for v := range strings.SplitSeq(env(k), ",") {
		if v = strings.ToLower(strings.TrimSpace(v)); v != "" {
			out = append(out, v)
		}
	}
	return out
}

func main() {
	s := &srv{
		webURL:       strings.TrimRight(strings.Split(env("WEB_URL"), ",")[0], "/"),
		clientID:     env("GOOGLE_CLIENT_ID"),
		clientSecret: env("GOOGLE_CLIENT_SECRET"),
		secret:       []byte(env("SESSION_SECRET")),
		vaultSecret:  []byte(env("VAULT_SECRET")),
		allowed:      list("ALLOWED_EMAILS"),
		admins:       list("OWNER_ADMIN"),
		bucket:       env("R2_BUCKET"),
		http:         &http.Client{Timeout: 30 * time.Second},
	}
	if len(s.secret) < 32 || len(s.vaultSecret) < 32 || s.webURL == "" || s.bucket == "" {
		log.Fatal("thiếu env: WEB_URL, SESSION_SECRET (>=32), VAULT_SECRET (>=32), R2_*")
	}
	if s.clientID == "" || s.clientSecret == "" {
		log.Println("chưa có GOOGLE_CLIENT_ID/SECRET, đăng nhập sẽ báo lỗi 503")
	}
	endpoint := strings.TrimPrefix(strings.TrimPrefix(env("R2_ENDPOINT"), "https://"), "http://")
	var err error
	s.store, err = minio.New(endpoint, &minio.Options{
		Creds:  credentials.NewStaticV4(env("R2_ACCESS_KEY_ID"), env("R2_SECRET_ACCESS_KEY"), ""),
		Secure: !strings.HasPrefix(env("R2_ENDPOINT"), "http://"),
		Region: "auto",
	})
	if err != nil {
		log.Fatal(err)
	}
	log.Println("listen :8080")
	log.Fatal(http.ListenAndServe(":8080", s.routes()))
}

func (s *srv) routes() http.Handler {
	m := http.NewServeMux()
	m.HandleFunc("GET /healthz", func(w http.ResponseWriter, r *http.Request) { w.Write([]byte("ok")) })
	m.HandleFunc("GET /api/v1/auth/google", s.authStart)
	m.HandleFunc("GET /api/v1/auth/google/callback", s.authCallback)
	m.HandleFunc("GET /api/v1/me", s.user(s.me))
	m.HandleFunc("GET /api/v1/vault", s.user(s.getVault))
	m.HandleFunc("GET /api/v1/vault/key", s.user(s.vaultKeyFor))
	m.HandleFunc("PUT /api/v1/vault", s.user(s.putVault))
	m.HandleFunc("GET /api/v1/admin/accounts", s.user(s.admin(s.accounts)))
	m.HandleFunc("DELETE /api/v1/admin/accounts/{email}", s.user(s.admin(s.deleteAccount)))
	return m
}

func send(w http.ResponseWriter, code int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(code)
	json.NewEncoder(w).Encode(v)
}

func fail(w http.ResponseWriter, code int, msg string) {
	send(w, code, map[string]string{"error": msg})
}

func oops(w http.ResponseWriter, r *http.Request, err error) {
	log.Println("lỗi:", err)
	fail(w, 500, tr(r, "Lỗi hệ thống", "System error"))
}

// App gửi Accept-Language: en thì báo lỗi tiếng Anh
func tr(r *http.Request, vi, en string) string {
	return pick(strings.HasPrefix(r.Header.Get("Accept-Language"), "en"), vi, en)
}

func pick(en bool, vi, enMsg string) string {
	if en {
		return enMsg
	}
	return vi
}

// Redirect về app có ?lang=en
func redirEn(redirect string) bool {
	u, err := url.Parse(redirect)
	return err == nil && u.Query().Get("lang") == "en"
}

// Token dạng base64(kind+payload|exp).hmac. kind "u:" = phiên đăng nhập, "s:" = state OAuth
func (s *srv) sign(payload string, ttl time.Duration) string {
	p := base64.RawURLEncoding.EncodeToString(fmt.Appendf(nil, "%s|%d", payload, time.Now().Add(ttl).Unix()))
	m := hmac.New(sha256.New, s.secret)
	m.Write([]byte(p))
	return p + "." + base64.RawURLEncoding.EncodeToString(m.Sum(nil))
}

func (s *srv) verify(tok, kind string) (string, bool) {
	p, sig, ok := strings.Cut(tok, ".")
	got, err := base64.RawURLEncoding.DecodeString(sig)
	if !ok || err != nil {
		return "", false
	}
	m := hmac.New(sha256.New, s.secret)
	m.Write([]byte(p))
	raw, err := base64.RawURLEncoding.DecodeString(p)
	if !hmac.Equal(got, m.Sum(nil)) || err != nil {
		return "", false
	}
	i := bytes.LastIndexByte(raw, '|')
	if i < 0 {
		return "", false
	}
	exp, err := strconv.ParseInt(string(raw[i+1:]), 10, 64)
	payload, ok := strings.CutPrefix(string(raw[:i]), kind)
	if err != nil || !ok || time.Now().Unix() > exp {
		return "", false
	}
	return payload, true
}

func (s *srv) isAdmin(email string) bool { return slices.Contains(s.admins, email) }

// ALLOWED_EMAILS nhận email hoặc "@domain"; trống thì chỉ admin vào được
func (s *srv) isAllowed(email string) bool {
	if s.isAdmin(email) {
		return true
	}
	at := strings.LastIndexByte(email, '@')
	return at > 0 && (slices.Contains(s.allowed, email) || slices.Contains(s.allowed, email[at:]))
}

// Chỉ trả token về app (kickterm://) hoặc CLI đang nghe ở máy mình (127.0.0.1)
func okRedirect(raw string) bool {
	u, err := url.Parse(raw)
	if err != nil {
		return false
	}
	return u.Scheme == "kickterm" || (u.Scheme == "http" && (u.Hostname() == "127.0.0.1" || u.Hostname() == "localhost") && u.Port() != "")
}

func withQuery(raw string, q url.Values) string {
	u, _ := url.Parse(raw)
	v := u.Query()
	for k := range q {
		v.Set(k, q.Get(k))
	}
	u.RawQuery = v.Encode()
	return u.String()
}

func (s *srv) callbackURL() string { return s.webURL + "/api/v1/auth/google/callback" }

func (s *srv) authStart(w http.ResponseWriter, r *http.Request) {
	if s.clientID == "" || s.clientSecret == "" {
		fail(w, 503, tr(r, "Server chưa cấu hình Google", "Google sign-in is not configured on the server"))
		return
	}
	redirect := r.URL.Query().Get("redirect")
	if !okRedirect(redirect) {
		fail(w, 400, tr(r, "redirect không hợp lệ", "invalid redirect"))
		return
	}
	q := url.Values{
		"client_id":     {s.clientID},
		"redirect_uri":  {s.callbackURL()},
		"response_type": {"code"},
		"scope":         {"openid email"},
		"state":         {s.sign("s:"+redirect, 10*time.Minute)},
		"prompt":        {"select_account"},
	}
	http.Redirect(w, r, "https://accounts.google.com/o/oauth2/v2/auth?"+q.Encode(), http.StatusFound)
}

func (s *srv) authCallback(w http.ResponseWriter, r *http.Request) {
	redirect, ok := s.verify(r.URL.Query().Get("state"), "s:")
	if !ok || !okRedirect(redirect) {
		fail(w, 400, tr(r, "Phiên đăng nhập hết hạn, thử lại", "Sign-in session expired, try again"))
		return
	}
	en := redirEn(redirect)
	code := r.URL.Query().Get("code")
	if code == "" {
		http.Redirect(w, r, withQuery(redirect, url.Values{"error": {pick(en, "Đã huỷ đăng nhập", "Sign-in cancelled")}}), http.StatusFound)
		return
	}
	email, err := s.googleEmail(r.Context(), code)
	if err != nil {
		log.Println("google:", err)
		http.Redirect(w, r, withQuery(redirect, url.Values{"error": {pick(en, "Google từ chối đăng nhập", "Google rejected the sign-in")}}), http.StatusFound)
		return
	}
	if !s.isAllowed(email) {
		log.Println("chặn đăng nhập:", email)
		http.Redirect(w, r, withQuery(redirect, url.Values{"error": {email + pick(en, " chưa được cấp quyền", " is not allowed")}}), http.StatusFound)
		return
	}
	http.Redirect(w, r, withQuery(redirect, url.Values{"token": {s.sign("u:"+email, tokenTTL)}, "email": {email}}), http.StatusFound)
}

// id_token lấy thẳng từ Google qua TLS bằng client secret nên không cần kiểm chữ ký (OIDC 3.1.3.7)
func (s *srv) googleEmail(ctx context.Context, code string) (string, error) {
	form := url.Values{
		"code":          {code},
		"client_id":     {s.clientID},
		"client_secret": {s.clientSecret},
		"redirect_uri":  {s.callbackURL()},
		"grant_type":    {"authorization_code"},
	}
	req, _ := http.NewRequestWithContext(ctx, "POST", "https://oauth2.googleapis.com/token", strings.NewReader(form.Encode()))
	req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	res, err := s.http.Do(req)
	if err != nil {
		return "", err
	}
	defer res.Body.Close()
	var t struct {
		IDToken string `json:"id_token"`
	}
	if err := json.NewDecoder(res.Body).Decode(&t); err != nil || t.IDToken == "" {
		return "", fmt.Errorf("token endpoint %d", res.StatusCode)
	}
	parts := strings.Split(t.IDToken, ".")
	if len(parts) != 3 {
		return "", fmt.Errorf("id_token lỗi")
	}
	raw, err := base64.RawURLEncoding.DecodeString(parts[1])
	if err != nil {
		return "", err
	}
	var c struct {
		Email    string `json:"email"`
		Verified bool   `json:"email_verified"`
		Aud      string `json:"aud"`
		Iss      string `json:"iss"`
	}
	if err := json.Unmarshal(raw, &c); err != nil {
		return "", err
	}
	if c.Aud != s.clientID || !c.Verified || strings.TrimPrefix(c.Iss, "https://") != strings.TrimPrefix(googleISS, "https://") {
		return "", fmt.Errorf("claims sai: aud=%s iss=%s verified=%v", c.Aud, c.Iss, c.Verified)
	}
	return strings.ToLower(c.Email), nil
}

type userHandler func(w http.ResponseWriter, r *http.Request, email string)

func (s *srv) user(h userHandler) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		email, ok := s.verify(strings.TrimPrefix(r.Header.Get("Authorization"), "Bearer "), "u:")
		if !ok || !s.isAllowed(email) {
			fail(w, 401, tr(r, "Chưa đăng nhập hoặc hết quyền", "Not signed in or access revoked"))
			return
		}
		h(w, r, email)
	}
}

func (s *srv) admin(h userHandler) userHandler {
	return func(w http.ResponseWriter, r *http.Request, email string) {
		if !s.isAdmin(email) {
			fail(w, 403, tr(r, "Chỉ admin", "Admins only"))
			return
		}
		h(w, r, email)
	}
}

func (s *srv) me(w http.ResponseWriter, r *http.Request, email string) {
	send(w, 200, map[string]any{"email": email, "is_admin": s.isAdmin(email)})
}

func vaultKey(email string) string { return "vaults/" + email + ".kick" }

// Khoá mã hoá vault của từng account: đăng nhập Google là mở được, không cần master password.
// Đổi VAULT_SECRET = mọi vault không mở được nữa.
func (s *srv) vaultKeyFor(w http.ResponseWriter, r *http.Request, email string) {
	m := hmac.New(sha256.New, s.vaultSecret)
	m.Write([]byte("kick-vault-v1:" + email))
	w.Header().Set("Cache-Control", "no-store")
	send(w, 200, map[string]string{"key": hex.EncodeToString(m.Sum(nil))})
}

func (s *srv) getVault(w http.ResponseWriter, r *http.Request, email string) {
	obj, err := s.store.GetObject(r.Context(), s.bucket, vaultKey(email), minio.GetObjectOptions{})
	if err == nil {
		var data []byte
		if data, err = io.ReadAll(obj); err == nil {
			w.Header().Set("Content-Type", "application/json")
			w.Write(data)
			return
		}
	}
	if minio.ToErrorResponse(err).Code == "NoSuchKey" {
		fail(w, 404, tr(r, "Chưa có vault", "No vault yet"))
		return
	}
	oops(w, r, err)
}

// Vault đã mã hoá ở máy (master password), server chỉ cất blob
func (s *srv) putVault(w http.ResponseWriter, r *http.Request, email string) {
	data, err := io.ReadAll(io.LimitReader(r.Body, maxVault+1))
	if err != nil {
		oops(w, r, err)
		return
	}
	var env struct {
		V    int    `json:"v"`
		Data string `json:"data"`
	}
	if len(data) > maxVault || json.Unmarshal(data, &env) != nil || env.V != 1 || env.Data == "" {
		fail(w, 400, tr(r, "Vault không hợp lệ", "Invalid vault"))
		return
	}
	if _, err := s.store.PutObject(r.Context(), s.bucket, vaultKey(email), bytes.NewReader(data), int64(len(data)), minio.PutObjectOptions{ContentType: "application/json"}); err != nil {
		oops(w, r, err)
		return
	}
	send(w, 200, map[string]bool{"ok": true})
}

func (s *srv) accounts(w http.ResponseWriter, r *http.Request, _ string) {
	type acc struct {
		Email   string    `json:"email"`
		Size    int64     `json:"size"`
		Updated time.Time `json:"updated"`
	}
	out := []acc{}
	for o := range s.store.ListObjects(r.Context(), s.bucket, minio.ListObjectsOptions{Prefix: "vaults/"}) {
		if o.Err != nil {
			oops(w, r, o.Err)
			return
		}
		out = append(out, acc{strings.TrimSuffix(strings.TrimPrefix(o.Key, "vaults/"), ".kick"), o.Size, o.LastModified})
	}
	send(w, 200, out)
}

func (s *srv) deleteAccount(w http.ResponseWriter, r *http.Request, admin string) {
	target := strings.ToLower(r.PathValue("email"))
	if err := s.store.RemoveObject(r.Context(), s.bucket, vaultKey(target), minio.RemoveObjectOptions{}); err != nil {
		oops(w, r, err)
		return
	}
	log.Printf("admin %s xoá vault %s peer=%s cf=%s", admin, target, r.RemoteAddr, r.Header.Get("CF-Connecting-IP"))
	send(w, 200, map[string]bool{"ok": true})
}
