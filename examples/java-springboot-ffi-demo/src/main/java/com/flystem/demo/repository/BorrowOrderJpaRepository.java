package com.flystem.demo.repository;

import com.flystem.demo.entity.BorrowOrderEntity;
import org.springframework.data.jpa.repository.JpaRepository;

import java.util.UUID;

public interface BorrowOrderJpaRepository extends JpaRepository<BorrowOrderEntity, UUID> {
}
