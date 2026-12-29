package filter

import (
	"strings"

	"tariff/internal/record"
)

type tokenKind int

const (
	tokenEnd tokenKind = iota
	tokenWord
	tokenQuoted
	tokenOperator
	tokenOpen
	tokenClose
	tokenAnd
	tokenOr
	tokenNot
)

// token is a piece of a filter. text is set for words and quoted texts,
// operator for operators.
type token struct {
	kind     tokenKind
	at       int // from 1
	text     string
	operator Operator
}

var keywords = map[string]tokenKind{
	"and": tokenAnd,
	"or":  tokenOr,
	"not": tokenNot,
}

const wordCharacters = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.-_"

// tokenize cuts a filter into tokens. The last is always a tokenEnd.
func tokenize(text string) ([]token, error) {
	var tokens []token
	for i := 0; i < len(text); {
		if text[i] == ' ' {
			i++
			continue
		}
		tok, length, err := nextToken(text[i:], i+1)
		if err != nil {
			return nil, err
		}
		tokens = append(tokens, tok)
		i += length
	}
	return append(tokens, token{kind: tokenEnd, at: len(text) + 1}), nil
}

// nextToken reads the token that s starts with, and its length. The token
// stands at the given place of the filter.
func nextToken(s string, at int) (token, int, error) {
	switch s[0] {
	case '(':
		return token{kind: tokenOpen, at: at}, 1, nil
	case ')':
		return token{kind: tokenClose, at: at}, 1, nil
	case '"':
		text, length, ok := record.Unquote(s)
		if !ok {
			return token{}, 0, &SyntaxError{At: at, What: "malformed quote"}
		}
		return token{kind: tokenQuoted, at: at, text: text}, length, nil
	}
	if op, ok := leadingOperator(s); ok {
		return token{kind: tokenOperator, at: at, operator: op}, len(op.String()), nil
	}
	word := s[:len(s)-len(strings.TrimLeft(s, wordCharacters))]
	if word == "" {
		return token{}, 0, &SyntaxError{At: at, What: "unexpected character"}
	}
	kind, isKeyword := keywords[word]
	if !isKeyword {
		kind = tokenWord
	}
	return token{kind: kind, at: at, text: word}, len(word), nil
}

// leadingOperator returns the longest operator that s starts with.
func leadingOperator(s string) (Operator, bool) {
	var longest Operator
	found := false
	for i, text := range operatorTexts {
		if strings.HasPrefix(s, text) && (!found || len(text) > len(longest.String())) {
			longest, found = Operator(i), true
		}
	}
	return longest, found
}
